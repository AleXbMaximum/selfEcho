use crate::{
    control::ControlConn,
    file::FileConn,
    identity::Identity,
    pairing::PairConn,
    tls::{Accepted, Purpose, Tls},
    NetError, Result,
};
use selfecho_model::id::DeviceId;
use std::{
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::net::TcpListener;

pub(crate) struct Device {
    pub identity: Identity,
    pub tls: Tls,
    pub listener: TcpListener,
    pub address: SocketAddr,
}

impl Device {
    pub async fn new() -> Self {
        let identity = Identity::generate().unwrap();
        let tls = Tls::new(&identity).unwrap();
        // Bound to loopback itself: the kernel hands a wildcard socket a port that another program
        // already holds on 127.0.0.1, and that program would then answer connections meant here.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        Self { identity, tls, listener, address }
    }

    pub fn id(&self) -> DeviceId {
        self.identity.id()
    }

    pub async fn accept(&self) -> Result<Accepted> {
        let (tcp, _) = tokio::time::timeout(Duration::from_secs(10), self.listener.accept())
            .await
            .map_err(|_| NetError::TimedOut)??;
        self.tls.accept(tcp).await
    }
}

/// `dialer` connects to `listener`; each returns (the dialer's end, the listener's end).
pub(crate) async fn control_pair(dialer: &Device, listener: &Device) -> (ControlConn, ControlConn) {
    let addresses = [listener.address];
    let (dialed, accepted) =
        tokio::join!(dialer.tls.control(listener.id(), &addresses), listener.accept());
    let Purpose::Control(accepted) = accepted.unwrap().purpose else {
        panic!("not a control connection")
    };
    (dialed.unwrap(), accepted)
}

pub(crate) async fn file_pair(dialer: &Device, listener: &Device) -> (FileConn, FileConn) {
    let addresses = [listener.address];
    let (dialed, accepted) =
        tokio::join!(dialer.tls.file(listener.id(), &addresses), listener.accept());
    let Purpose::File(accepted) = accepted.unwrap().purpose else {
        panic!("not a file connection")
    };
    (dialed.unwrap(), accepted)
}

pub(crate) async fn pair_pair(dialer: &Device, listener: &Device) -> (PairConn, PairConn) {
    let addresses = [listener.address];
    let (dialed, accepted) = tokio::join!(dialer.tls.pair(None, &addresses), listener.accept());
    let Purpose::Pair(accepted) = accepted.unwrap().purpose else {
        panic!("not a pairing connection")
    };
    (dialed.unwrap(), accepted)
}
