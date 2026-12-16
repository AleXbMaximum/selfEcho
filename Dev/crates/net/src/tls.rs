//! Listening, dialing and the TLS handshake.

use crate::{
    control::ControlConn, file::FileConn, identity::Identity, pairing::PairConn, within, NetError,
    Result, Stream,
};
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        Resumption,
    },
    crypto::{verify_tls13_signature, CryptoProvider, WebPkiSupportedAlgorithms},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::{
        danger::{ClientCertVerified, ClientCertVerifier},
        NoServerSessionStorage, ParsedCertificate,
    },
    CertificateError, ClientConfig, CommonState, DigitallySignedStruct, DistinguishedName,
    ServerConfig, SignatureScheme,
};
use selfecho_model::id::DeviceId;
use socket2::{Domain, Protocol, SockRef, Socket, TcpKeepalive, Type};
use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};

/// The port selfEcho asks for, so that a device can be added by address alone.
pub const DEFAULT_PORT: u16 = 47651;

const ALPN_CONTROL: &[u8] = b"selfecho/1";
const ALPN_FILE: &[u8] = b"selfecho-file/1";
const ALPN_PAIR: &[u8] = b"selfecho-pair/1";

const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);
const DIAL_LIMIT: Duration = Duration::from_secs(8);
const DIAL_STAGGER: Duration = Duration::from_millis(250);

/// Listens on IPv4 and IPv6. Takes any free port when `port` is in use.
pub async fn listen(port: u16) -> Result<TcpListener> {
    match bind(port) {
        Err(e) if e.kind() == io::ErrorKind::AddrInUse && port != 0 => Ok(bind(0)?),
        bound => Ok(bound?),
    }
}

fn bind(port: u16) -> io::Result<TcpListener> {
    match bind_on(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)), true) {
        Err(e)
            if matches!(e.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied) =>
        {
            Err(e)
        }
        // A system without IPv6, or one that refuses dual-stack sockets, still gets IPv4.
        Err(_) => bind_on(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)), false),
        bound => bound,
    }
}

fn bind_on(address: SocketAddr, dual_stack: bool) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::for_address(address), Type::STREAM, Some(Protocol::TCP))?;
    if dual_stack {
        socket.set_only_v6(false)?;
    }
    // On Windows SO_REUSEADDR lets another process take the port from under us.
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&address.into())?;
    socket.listen(1024)?;
    TcpListener::from_std(socket.into())
}

fn tune(tcp: &TcpStream) -> io::Result<()> {
    tcp.set_nodelay(true)?;
    let keepalive = TcpKeepalive::new().with_time(Duration::from_secs(30));
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "windows",
        target_os = "linux",
        target_os = "android"
    ))]
    let keepalive = keepalive.with_interval(Duration::from_secs(10)).with_retries(3);
    SockRef::from(tcp).set_tcp_keepalive(&keepalive)
}

/// A peer reached over IPv4 shows as an IPv4-mapped IPv6 address on a dual-stack listener.
fn canonical(address: SocketAddr) -> SocketAddr {
    SocketAddr::new(address.ip().to_canonical(), address.port())
}

pub(crate) fn provider() -> Arc<CryptoProvider> {
    // Deprecated for lacking post-quantum key exchange, which only aws-lc offers, and aws-lc does
    // not build on the Windows machine.
    #[allow(deprecated)]
    Arc::new(rustls::crypto::ring::default_provider())
}

#[derive(Clone)]
pub struct Tls {
    local: DeviceId,
    server: Arc<ServerConfig>,
    control: Arc<ClientConfig>,
    file: Arc<ClientConfig>,
    pair: Arc<ClientConfig>,
}

/// A connection from another device, whose `DeviceId` the handshake proved.
pub struct Accepted {
    pub peer: DeviceId,
    pub purpose: Purpose,
}

pub enum Purpose {
    Control(ControlConn),
    File(FileConn),
    Pair(PairConn),
}

impl Tls {
    pub fn new(identity: &Identity) -> Result<Self> {
        let provider = provider();
        let verifier =
            Arc::new(PeerVerifier { algorithms: provider.signature_verification_algorithms });
        let chain = vec![CertificateDer::from(identity.certificate().to_vec())];
        let key = || PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key().to_vec()));

        let mut server = ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(verifier.clone())
            .with_single_cert(chain.clone(), key())?;
        server.alpn_protocols = [ALPN_CONTROL, ALPN_FILE, ALPN_PAIR].map(<[u8]>::to_vec).to_vec();
        // A resumed session skips the certificates, and with them the proof of who the peer is.
        server.session_storage = Arc::new(NoServerSessionStorage {});
        server.send_tls13_tickets = 0;
        server.max_early_data_size = 0;

        let client = |alpn: &[u8]| -> Result<Arc<ClientConfig>> {
            let mut config = ClientConfig::builder_with_provider(provider.clone())
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .dangerous()
                .with_custom_certificate_verifier(verifier.clone())
                .with_client_auth_cert(chain.clone(), key())?;
            config.alpn_protocols = vec![alpn.to_vec()];
            config.resumption = Resumption::disabled();
            config.enable_early_data = false;
            config.enable_sni = false;
            Ok(Arc::new(config))
        };
        Ok(Self {
            local: identity.id(),
            server: Arc::new(server),
            control: client(ALPN_CONTROL)?,
            file: client(ALPN_FILE)?,
            pair: client(ALPN_PAIR)?,
        })
    }

    /// Finishes the handshake, within ten seconds.
    pub async fn accept(&self, tcp: TcpStream) -> Result<Accepted> {
        tune(&tcp)?;
        let address = canonical(tcp.peer_addr()?);
        let acceptor = TlsAcceptor::from(self.server.clone());
        let stream =
            within(HANDSHAKE_LIMIT, async { acceptor.accept(tcp).await.map_err(handshake_error) })
                .await?;
        let (_, state) = stream.get_ref();
        let peer = peer_id(state)?;
        let alpn = state.alpn_protocol().map(<[u8]>::to_vec);
        let stream = TlsStream::Server(stream);
        let purpose = match alpn.as_deref() {
            Some(ALPN_CONTROL) => Purpose::Control(ControlConn::new(peer, address, stream)),
            Some(ALPN_FILE) => Purpose::File(FileConn::new(peer, stream)),
            Some(ALPN_PAIR) => Purpose::Pair(PairConn::new(peer, address, self.local, stream)),
            _ => return Err(NetError::Tls(rustls::Error::NoApplicationProtocol)),
        };
        Ok(Accepted { peer, purpose })
    }

    /// Tries the addresses in order, starting the next one after a short wait, and keeps the first
    /// that answers as `peer`.
    pub async fn control(&self, peer: DeviceId, addresses: &[SocketAddr]) -> Result<ControlConn> {
        let (peer, address, stream) = dial(&self.control, Some(peer), addresses).await?;
        Ok(ControlConn::new(peer, address, stream))
    }

    pub async fn file(&self, peer: DeviceId, addresses: &[SocketAddr]) -> Result<FileConn> {
        let (peer, _, stream) = dial(&self.file, Some(peer), addresses).await?;
        Ok(FileConn::new(peer, stream))
    }

    /// `peer` is `None` when the user typed an address and the id is not known yet.
    pub async fn pair(&self, peer: Option<DeviceId>, addresses: &[SocketAddr]) -> Result<PairConn> {
        let (peer, address, stream) = dial(&self.pair, peer, addresses).await?;
        Ok(PairConn::new(peer, address, self.local, stream))
    }
}

type Dialed = (DeviceId, SocketAddr, Stream);

async fn dial(
    config: &Arc<ClientConfig>,
    expected: Option<DeviceId>,
    addresses: &[SocketAddr],
) -> Result<Dialed> {
    if addresses.is_empty() {
        return Err(NetError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no address is known for that device",
        )));
    }
    // Dropping the set when the limit passes or a winner returns aborts every other attempt.
    within(DIAL_LIMIT, async {
        let mut attempts = JoinSet::new();
        let mut queue = addresses.iter().copied();
        let mut worst: Option<NetError> = None;
        // Each turn of the loop follows a stagger, a failure or an empty set: all three start the
        // next address.
        loop {
            if let Some(address) = queue.next() {
                attempts.spawn(attempt(config.clone(), expected, address));
            }
            let joined = if queue.len() > 0 {
                match tokio::time::timeout(DIAL_STAGGER, attempts.join_next()).await {
                    Ok(joined) => joined,
                    Err(_) => continue,
                }
            } else {
                attempts.join_next().await
            };
            match joined {
                None if queue.len() > 0 => {}
                None => break,
                Some(Ok(Ok(dialed))) => return Ok(dialed),
                Some(Ok(Err(e))) => {
                    if worst.as_ref().is_none_or(|w| progress(&e) >= progress(w)) {
                        worst = Some(e);
                    }
                }
                Some(Err(e)) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
                Some(Err(e)) => return Err(NetError::Io(io::Error::other(e))),
            }
        }
        Err(worst.expect("at least one address was tried"))
    })
    .await
}

/// How far an attempt got, so that the error reported is the most telling one.
fn progress(error: &NetError) -> u8 {
    match error {
        NetError::Io(_) => 0,
        NetError::TimedOut => 1,
        NetError::WrongDevice => 3,
        _ => 2,
    }
}

async fn attempt(
    config: Arc<ClientConfig>,
    expected: Option<DeviceId>,
    address: SocketAddr,
) -> Result<Dialed> {
    let tcp = TcpStream::connect(address).await?;
    tune(&tcp)?;
    let offered = config.alpn_protocols[0].clone();
    // SNI is off, so this name never leaves the device; rustls only needs one.
    let name = ServerName::try_from("selfecho.invalid").expect("a valid DNS name");
    let connector = TlsConnector::from(config);
    let stream = within(HANDSHAKE_LIMIT, async {
        connector.connect(name, tcp).await.map_err(handshake_error)
    })
    .await?;
    let (_, state) = stream.get_ref();
    // rustls lets a server that ignores ALPN finish the handshake without choosing one.
    if state.alpn_protocol() != Some(offered.as_slice()) {
        return Err(NetError::Tls(rustls::Error::NoApplicationProtocol));
    }
    let peer = peer_id(state)?;
    if expected.is_some_and(|expected| expected != peer) {
        return Err(NetError::WrongDevice);
    }
    Ok((peer, canonical(address), TlsStream::Client(stream)))
}

fn peer_id(state: &CommonState) -> Result<DeviceId> {
    match state.peer_certificates() {
        Some([certificate]) => Ok(DeviceId(*blake3::hash(certificate).as_bytes())),
        _ => Err(NetError::Tls(rustls::Error::NoCertificatesPresented)),
    }
}

fn handshake_error(error: io::Error) -> NetError {
    match error.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>()) {
        Some(tls) => NetError::Tls(tls.clone()),
        None => NetError::Io(error),
    }
}

/// Accepts any single self-signed certificate: the id is its hash, and membership is the
/// caller's decision. The handshake signature is still checked against the certificate's key,
/// which is what stops a device from presenting a certificate it has no key for.
#[derive(Debug)]
struct PeerVerifier {
    algorithms: WebPkiSupportedAlgorithms,
}

impl PeerVerifier {
    fn check(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
    ) -> std::result::Result<(), rustls::Error> {
        if !intermediates.is_empty() {
            return Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ));
        }
        ParsedCertificate::try_from(end_entity)?;
        Ok(())
    }

    fn tls12() -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not offered".into()))
    }

    fn tls13(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, certificate, signature, &self.algorithms)
    }
}

impl ServerCertVerifier for PeerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        self.check(end_entity, intermediates).map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Self::tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.tls13(message, certificate, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

impl ClientCertVerifier for PeerVerifier {
    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        self.check(end_entity, intermediates).map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Self::tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.tls13(message, certificate, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        control::{FrameReader, FrameWriter},
        testing::Device,
    };
    use rustls::{
        client::ResolvesClientCert,
        server::{ClientHello, ResolvesServerCert},
        sign::CertifiedKey,
    };
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn connections_can_move_between_tasks() {
        fn send<T: Send>() {}
        send::<ControlConn>();
        send::<FrameReader>();
        send::<FrameWriter>();
        send::<FileConn>();
        send::<PairConn>();
        send::<Tls>();
    }

    #[tokio::test]
    async fn the_handshake_proves_both_ids_for_every_purpose() {
        let (a, b) = (Device::new().await, Device::new().await);
        let addresses = [b.address];
        for purpose in ["control", "file", "pair"] {
            let dial = async {
                match purpose {
                    "control" => {
                        a.tls.control(b.id(), &addresses).await.map(|c| (c.peer, Some(c.address)))
                    }
                    "file" => a.tls.file(b.id(), &addresses).await.map(|c| (c.peer, None)),
                    _ => a.tls.pair(None, &addresses).await.map(|c| (c.peer, Some(c.address))),
                }
            };
            let (dialed, accepted) = tokio::join!(dial, b.accept());
            let (dialed_peer, dialed_address) = dialed.unwrap();
            let accepted = accepted.unwrap();
            assert_eq!(dialed_peer, b.id(), "{purpose}");
            assert_eq!(accepted.peer, a.id(), "{purpose}");
            if let Some(address) = dialed_address {
                assert_eq!(address, b.address);
            }
            match (purpose, accepted.purpose) {
                ("control", Purpose::Control(conn)) => {
                    assert_eq!(conn.peer, a.id());
                    assert!(conn.address.is_ipv4() && conn.address.ip().is_loopback());
                    assert_ne!(conn.address.port(), b.address.port());
                }
                ("file", Purpose::File(conn)) => assert_eq!(conn.peer, a.id()),
                ("pair", Purpose::Pair(conn)) => {
                    assert_eq!(conn.peer, a.id());
                    assert!(conn.address.is_ipv4() && conn.address.ip().is_loopback());
                }
                _ => panic!("{purpose} arrived as another purpose"),
            }
        }
    }

    #[derive(Debug)]
    struct Fixed(Arc<CertifiedKey>);

    impl ResolvesClientCert for Fixed {
        fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
            Some(self.0.clone())
        }

        fn has_certs(&self) -> bool {
            true
        }
    }

    impl ResolvesServerCert for Fixed {
        fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
            Some(self.0.clone())
        }
    }

    /// `victim`'s certificate with `thief`'s key.
    fn stolen(victim: &Identity, thief: &Identity) -> Arc<CertifiedKey> {
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(thief.key().to_vec()));
        Arc::new(CertifiedKey::new(
            vec![CertificateDer::from(victim.certificate().to_vec())],
            provider().key_provider.load_private_key(key).unwrap(),
        ))
    }

    fn verifier() -> Arc<PeerVerifier> {
        Arc::new(PeerVerifier { algorithms: provider().signature_verification_algorithms })
    }

    fn raw_client(certified: Arc<CertifiedKey>, alpn: &[&[u8]]) -> TlsConnector {
        let mut config = ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(verifier())
            .with_client_cert_resolver(Arc::new(Fixed(certified)));
        config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        TlsConnector::from(Arc::new(config))
    }

    fn own(identity: &Identity) -> Arc<CertifiedKey> {
        stolen(identity, identity)
    }

    async fn raw_dial(connector: TlsConnector, address: SocketAddr) -> io::Result<()> {
        let tcp = TcpStream::connect(address).await?;
        let mut stream =
            connector.connect(ServerName::try_from("selfecho.invalid").unwrap(), tcp).await?;
        // A TLS 1.3 client finishes before the server has checked its certificate; a read shows
        // whether the server went on or sent an alert.
        stream.write_all(b"x").await?;
        let mut byte = [0u8; 1];
        match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut byte)).await {
            Ok(read) => read.map(|_| ()),
            Err(_) => Ok(()),
        }
    }

    #[tokio::test]
    async fn a_client_with_a_certificate_but_not_its_key_is_refused() {
        let (victim, thief, target) =
            (Device::new().await, Device::new().await, Device::new().await);
        let connector = raw_client(stolen(&victim.identity, &thief.identity), &[ALPN_CONTROL]);
        let (dialed, accepted) = tokio::join!(raw_dial(connector, target.address), target.accept());
        assert!(matches!(accepted, Err(NetError::Tls(_))), "{:?}", accepted.err());
        assert!(dialed.is_err());
    }

    #[tokio::test]
    async fn a_server_with_a_certificate_but_not_its_key_is_refused() {
        let (victim, thief, dialer) =
            (Device::new().await, Device::new().await, Device::new().await);
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_client_cert_verifier(verifier())
            .with_cert_resolver(Arc::new(Fixed(stolen(&victim.identity, &thief.identity))));
        config.alpn_protocols = vec![ALPN_PAIR.to_vec(), ALPN_CONTROL.to_vec()];
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let serve = || async {
            let (tcp, _) = thief.listener.accept().await.unwrap();
            acceptor.accept(tcp).await.map(|_| ())
        };
        let addresses = [thief.address];
        for expected in [None, Some(victim.id())] {
            let (dialed, _) = tokio::join!(dialer.tls.pair(expected, &addresses), serve());
            assert!(matches!(dialed, Err(NetError::Tls(_))), "{expected:?}: {:?}", dialed.err());
        }
    }

    #[tokio::test]
    async fn a_different_device_at_the_address_is_wrong_device() {
        let (a, b, c) = (Device::new().await, Device::new().await, Device::new().await);
        let addresses = [b.address];
        let (dialed, _) = tokio::join!(a.tls.control(c.id(), &addresses), b.accept());
        assert!(matches!(dialed, Err(NetError::WrongDevice)), "{:?}", dialed.err());
    }

    #[tokio::test]
    async fn garbage_and_unknown_purposes_are_refused() {
        let (a, b) = (Device::new().await, Device::new().await);
        let garbage = async {
            let mut tcp = TcpStream::connect(b.address).await?;
            tcp.write_all(b"GET / HTTP/1.1\r\nHost: selfecho\r\n\r\n").await?;
            tcp.read(&mut [0u8; 64]).await.map(|_| ())
        };
        let (_, accepted) = tokio::join!(garbage, b.accept());
        assert!(accepted.is_err(), "plain text");
        for (label, alpn) in [("no ALPN", vec![]), ("unknown ALPN", vec![b"h2".as_slice()])] {
            let connector = raw_client(own(&a.identity), &alpn);
            let (_, accepted) = tokio::join!(raw_dial(connector, b.address), b.accept());
            assert!(matches!(accepted, Err(NetError::Tls(_))), "{label}: {:?}", accepted.err());
        }
    }

    #[tokio::test]
    async fn dialing_moves_past_dead_and_silent_addresses() {
        let (a, b) = (Device::new().await, Device::new().await);
        let dead = {
            let closed = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            closed.local_addr().unwrap()
        };
        let silent_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let silent = silent_listener.local_addr().unwrap();
        for (label, addresses) in
            [("dead first", vec![dead, b.address]), ("silent first", vec![silent, b.address])]
        {
            let started = Instant::now();
            let (dialed, accepted) = tokio::join!(a.tls.control(b.id(), &addresses), b.accept());
            let dialed = dialed.unwrap();
            assert_eq!(dialed.address, b.address, "{label}");
            assert_eq!(accepted.unwrap().peer, a.id(), "{label}");
            assert!(started.elapsed() < Duration::from_secs(2), "{label}: {:?}", started.elapsed());
        }
        let refused = a.tls.control(b.id(), &[dead]).await;
        assert!(matches!(refused, Err(NetError::Io(_))), "{:?}", refused.err());
        let none = a.tls.control(b.id(), &[]).await;
        assert!(matches!(none, Err(NetError::Io(_))), "{:?}", none.err());
    }

    #[tokio::test]
    async fn a_port_in_use_falls_back_to_a_free_one() {
        let first = listen(0).await.unwrap();
        let port = first.local_addr().unwrap().port();
        let second = listen(port).await.unwrap();
        assert_ne!(second.local_addr().unwrap().port(), port);
        assert!(first.local_addr().unwrap().is_ipv6(), "dual-stack where the system has IPv6");
    }
}
