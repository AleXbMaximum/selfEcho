//! Adding a device with six digits.
//!
//! Six digits are far too few to protect anything by themselves, so they never cross the network
//! and neither does anything an eavesdropper could test guesses against. Both sides run SPAKE2
//! with the digits as the password and prove to each other that they reached the same key, over
//! both certificate hashes. A device in the middle has other hashes and fails, and a wrong guess
//! costs a whole attempt. The caller limits the attempts.
//!
//! The joiner is SPAKE2 side A and the host side B, each named by the `DeviceId` TLS proved. The
//! confirmation key also takes the TLS exporter (RFC 5705), so the proofs hold only on this one
//! connection. The joiner proves first: a host never answers a wrong guess with anything that
//! depends on the code, so a guessing joiner learns only "wrong". Every message is a
//! length-prefixed MessagePack map naming its `step`.

use crate::{message, within, NetError, Result, Stream};
use selfecho_model::{
    entry::DeviceInfo,
    id::{DeviceId, GroupId},
};
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity as SpakeId, Password, Spake2};
use std::{io, net::SocketAddr, time::Duration};
use tokio::io::AsyncWriteExt;
use tokio_rustls::TlsStream;

pub struct PairConn {
    pub peer: DeviceId,
    /// The peer's end of the connection, on the dialing and the accepting side alike.
    pub address: SocketAddr,
    local: DeviceId,
    stream: Stream,
}

/// What a joining device receives once both sides have proved the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    pub group: GroupId,
    pub host: DeviceInfo,
    pub port: u16,
}

const MESSAGE_LIMIT: usize = 64 * 1024;
const STEP_LIMIT: Duration = Duration::from_secs(10);
const CONFIRM_CONTEXT: &str = "selfEcho 2026-12 pairing key confirmation";
const EXPORTER_LABEL: &[u8] = b"EXPORTER-selfEcho-pairing";

const START: &str = "start";
const SPAKE: &str = "spake";
const REFUSED: &str = "refused";
const PROOF: &str = "proof";
const WRONG_CODE: &str = "wrong-code";
const CONFIRM: &str = "confirm";
const DEVICE: &str = "device";
const REJECTED: &str = "rejected";
const DONE: &str = "done";

#[derive(Serialize, Deserialize)]
struct Step {
    step: String,
    #[serde(default, with = "serde_bytes", skip_serializing_if = "Option::is_none")]
    spake: Option<Vec<u8>>,
    #[serde(default, with = "serde_bytes", skip_serializing_if = "Option::is_none")]
    proof: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    welcome: Option<Welcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<DeviceInfo>,
}

impl Step {
    fn new(step: &str) -> Self {
        Self { step: step.to_owned(), spake: None, proof: None, welcome: None, device: None }
    }
}

/// Six random digits, leading zeros included.
pub fn new_code() -> Result<String> {
    // The largest multiple of 10^6 below 2^32; drawing again above it keeps every code equally likely.
    const BOUND: u32 = 4_294_000_000;
    loop {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).map_err(|e| {
            NetError::Io(io::Error::other(format!("the system random source failed: {e}")))
        })?;
        let draw = u32::from_le_bytes(bytes);
        if draw < BOUND {
            return Ok(format!("{:06}", draw % 1_000_000));
        }
    }
}

/// The two sides of one pairing attempt, as each side's own TLS connection names them.
struct Transcript {
    joiner: DeviceId,
    host: DeviceId,
    joiner_message: Vec<u8>,
    host_message: Vec<u8>,
    key: [u8; 32],
}

impl Transcript {
    fn proof(&self, direction: &[u8]) -> blake3::Hash {
        let mut hasher = blake3::Hasher::new_keyed(&self.key);
        for part in [
            direction,
            self.joiner.as_bytes(),
            self.host.as_bytes(),
            &self.joiner_message,
            &self.host_message,
        ] {
            hasher.update(&(part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        hasher.finalize()
    }

    fn joiner_proof(&self) -> blake3::Hash {
        self.proof(b"joiner to host")
    }

    fn host_proof(&self) -> blake3::Hash {
        self.proof(b"host to joiner")
    }
}

/// `blake3::Hash` compares in constant time.
fn proof_matches(received: Option<&[u8]>, expected: blake3::Hash) -> Result<bool> {
    let received =
        received.ok_or_else(|| NetError::Malformed("a pairing proof was missing".into()))?;
    let received = <[u8; 32]>::try_from(received)
        .map_err(|_| NetError::Malformed("a pairing proof had the wrong length".into()))?;
    Ok(blake3::Hash::from_bytes(received) == expected)
}

fn damaged() -> NetError {
    NetError::Malformed("the pairing exchange was damaged".into())
}

impl PairConn {
    pub(crate) fn new(
        peer: DeviceId,
        address: SocketAddr,
        local: DeviceId,
        stream: Stream,
    ) -> Self {
        Self { peer, address, local, stream }
    }

    /// On the device that shows the code. Returns who joined.
    ///
    /// `may_try` is asked when the joiner has committed to a code and nothing tells it yet whether
    /// the code is right. Saying yes uses up an attempt; a joiner that stalls before costs none.
    pub async fn host(
        mut self,
        code: &str,
        me: DeviceId,
        welcome: &Welcome,
        may_try: impl FnOnce() -> bool,
    ) -> Result<DeviceInfo> {
        if me != self.local || welcome.host.id != self.local {
            return Err(NetError::Identity(
                "the pairing details name another device than this one".into(),
            ));
        }
        let start = self.joiner_step(START).await?;
        let joiner_message = start.spake.ok_or_else(damaged)?;
        let (spake, host_message) = Spake2::<Ed25519Group>::start_b(
            &Password::new(code.as_bytes()),
            &SpakeId::new(self.peer.as_bytes()),
            &SpakeId::new(self.local.as_bytes()),
        );
        let shared = spake.finish(&joiner_message).map_err(|_| damaged())?;
        let transcript = Transcript {
            joiner: self.peer,
            host: self.local,
            key: self.confirm_key(&shared)?,
            joiner_message,
            host_message: host_message.clone(),
        };
        self.send(Step { spake: Some(host_message), ..Step::new(SPAKE) }).await?;

        let proof = self.joiner_step(PROOF).await?;
        if !may_try() {
            self.finish(Step::new(REFUSED)).await?;
            return Err(NetError::NotAccepting);
        }
        if !proof_matches(proof.proof.as_deref(), transcript.joiner_proof())? {
            self.finish(Step::new(WRONG_CODE)).await?;
            return Err(NetError::WrongCode);
        }
        let confirm = Step {
            proof: Some(transcript.host_proof().as_bytes().to_vec()),
            welcome: Some(welcome.clone()),
            ..Step::new(CONFIRM)
        };
        self.send(confirm).await?;

        let device = self.joiner_step(DEVICE).await?.device.ok_or_else(damaged)?;
        if device.id != self.peer {
            self.finish(Step::new(REJECTED)).await?;
            return Err(NetError::Malformed(
                "the new device described itself as another device than the one that connected"
                    .into(),
            ));
        }
        self.finish(Step::new(DONE)).await?;
        Ok(device)
    }

    /// On the device where the code is typed.
    pub async fn join(mut self, code: &str, me: &DeviceInfo) -> Result<Welcome> {
        let (spake, joiner_message) = Spake2::<Ed25519Group>::start_a(
            &Password::new(code.as_bytes()),
            &SpakeId::new(self.local.as_bytes()),
            &SpakeId::new(self.peer.as_bytes()),
        );
        self.send(Step { spake: Some(joiner_message.clone()), ..Step::new(START) }).await?;

        let reply = self.host_reply().await?;
        let host_message = match reply.step.as_str() {
            SPAKE => reply.spake.ok_or_else(damaged)?,
            REFUSED => return Err(NetError::NotAccepting),
            _ => return Err(damaged()),
        };
        let shared = spake.finish(&host_message).map_err(|_| damaged())?;
        let transcript = Transcript {
            joiner: self.local,
            host: self.peer,
            key: self.confirm_key(&shared)?,
            joiner_message,
            host_message,
        };
        let proof =
            Step { proof: Some(transcript.joiner_proof().as_bytes().to_vec()), ..Step::new(PROOF) };
        self.send(proof).await?;

        let reply = self.host_reply().await?;
        match reply.step.as_str() {
            CONFIRM => {}
            WRONG_CODE => return Err(NetError::WrongCode),
            REFUSED => return Err(NetError::NotAccepting),
            _ => return Err(damaged()),
        }
        if !proof_matches(reply.proof.as_deref(), transcript.host_proof())? {
            return Err(NetError::WrongCode);
        }
        let welcome = reply.welcome.ok_or_else(damaged)?;
        if welcome.host.id != self.peer {
            return Err(NetError::Malformed(
                "the other device described itself as another device than the one that answered"
                    .into(),
            ));
        }
        self.send(Step { device: Some(me.clone()), ..Step::new(DEVICE) }).await?;

        let reply = self.host_reply().await?;
        match reply.step.as_str() {
            DONE => {}
            REJECTED => {
                return Err(NetError::Identity(
                    "the other device found that this device's details do not match its key".into(),
                ))
            }
            _ => return Err(damaged()),
        }
        // Pairing is complete with DONE, and the host closes right after sending it, so our close
        // can meet a socket the host has already closed. Depending on timing and system that is
        // ConnectionReset, ConnectionAborted, BrokenPipe or NotConnected; none undoes the pairing.
        match within(STEP_LIMIT, async { Ok(self.stream.shutdown().await?) }).await {
            Err(NetError::Io(e)) if closed_by_peer(e.kind()) => {}
            closed => closed?,
        }
        Ok(welcome)
    }

    /// On the device that would show a code but is not: says so and closes.
    pub async fn refuse(mut self) -> Result<()> {
        // Reading the joiner's first message before closing keeps unread bytes from turning the
        // close into a reset, which could reach the joiner before the refusal does.
        self.joiner_step(START).await?;
        self.finish(Step::new(REFUSED)).await
    }

    fn confirm_key(&self, shared: &[u8]) -> Result<[u8; 32]> {
        let mut exported = [0u8; 32];
        match &self.stream {
            TlsStream::Client(s) => {
                s.get_ref().1.export_keying_material(&mut exported, EXPORTER_LABEL, None)
            }
            TlsStream::Server(s) => {
                s.get_ref().1.export_keying_material(&mut exported, EXPORTER_LABEL, None)
            }
        }?;
        let mut material = Vec::with_capacity(shared.len() + exported.len());
        material.extend_from_slice(shared);
        material.extend_from_slice(&exported);
        Ok(blake3::derive_key(CONFIRM_CONTEXT, &material))
    }

    async fn send(&mut self, step: Step) -> Result<()> {
        within(STEP_LIMIT, message::write(&mut self.stream, &step)).await
    }

    async fn finish(&mut self, step: Step) -> Result<()> {
        self.send(step).await?;
        within(STEP_LIMIT, async { Ok(self.stream.shutdown().await?) }).await
    }

    async fn receive(&mut self) -> Result<Option<Step>> {
        within(STEP_LIMIT, message::read(&mut self.stream, MESSAGE_LIMIT, "a pairing message"))
            .await
    }

    /// A host that ends the conversation early is no longer accepting.
    async fn host_reply(&mut self) -> Result<Step> {
        self.receive().await?.ok_or(NetError::NotAccepting)
    }

    async fn joiner_step(&mut self, step: &str) -> Result<Step> {
        let received = self.receive().await?.ok_or_else(|| {
            NetError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the new device stopped pairing before it finished",
            ))
        })?;
        match received.step == step {
            true => Ok(received),
            false => Err(damaged()),
        }
    }
}

fn closed_by_peer(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::NotConnected
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{pair_pair, Device};
    use selfecho_model::entry::Platform;

    fn info(device: &Device, name: &str) -> DeviceInfo {
        DeviceInfo { id: device.id(), name: name.into(), platform: Platform::Windows }
    }

    fn welcome(host: &Device) -> Welcome {
        Welcome { group: GroupId([5; 16]), host: info(host, "Mac"), port: 47651 }
    }

    #[test]
    fn codes_are_six_digits_and_cover_the_range() {
        let codes: Vec<String> = (0..2000).map(|_| new_code().unwrap()).collect();
        assert!(codes.iter().all(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_digit())));
        let distinct: std::collections::HashSet<_> = codes.iter().collect();
        assert!(distinct.len() > 1990, "codes repeat far too often");
        assert!(codes.iter().any(|c| c.starts_with('0')), "a leading zero never appeared");
    }

    #[derive(Debug, PartialEq)]
    enum Outcome {
        Paired,
        WrongCode,
        NotAccepting,
        Refused,
        Other,
    }

    fn outcome<T>(result: &Result<T>) -> Outcome {
        match result {
            Ok(_) => Outcome::Paired,
            Err(NetError::WrongCode) => Outcome::WrongCode,
            Err(NetError::NotAccepting) => Outcome::NotAccepting,
            Err(NetError::Malformed(_) | NetError::Identity(_)) => Outcome::Refused,
            Err(_) => Outcome::Other,
        }
    }

    #[tokio::test]
    async fn pairing_succeeds_only_with_the_right_code_and_an_honest_joiner() {
        use Outcome::*;
        #[derive(PartialEq)]
        enum Host {
            Open,
            OutOfAttempts,
            Closed,
        }
        use Host::*;
        for (label, join_code, honest, state, expected_host, expected_joiner) in [
            ("right code", "042917", true, Open, Paired, Paired),
            ("wrong code", "042918", true, Open, WrongCode, WrongCode),
            ("no attempt left", "042917", true, OutOfAttempts, NotAccepting, NotAccepting),
            ("refused", "042917", true, Closed, Paired, NotAccepting),
            ("joiner claims another id", "042917", false, Open, Refused, Refused),
        ] {
            let (joiner, host, other) =
                (Device::new().await, Device::new().await, Device::new().await);
            let (joining, hosting) = pair_pair(&joiner, &host).await;
            assert_eq!((joining.peer, hosting.peer), (host.id(), joiner.id()), "{label}");
            let me = info(if honest { &joiner } else { &other }, "Lab PC");
            let offered = welcome(&host);
            let hosted = async {
                if state == Closed {
                    return hosting.refuse().await.map(|()| None);
                }
                hosting.host("042917", host.id(), &offered, || state == Open).await.map(Some)
            };
            let (hosted, joined) = tokio::join!(hosted, joining.join(join_code, &me));
            assert_eq!(outcome(&hosted), expected_host, "{label}: host");
            assert_eq!(outcome(&joined), expected_joiner, "{label}: joiner");
            if expected_joiner == Paired {
                assert_eq!(hosted.unwrap(), Some(me), "{label}");
                assert_eq!(joined.unwrap(), offered, "{label}");
            }
        }
    }

    #[tokio::test]
    async fn a_device_in_the_middle_that_relays_everything_fails() {
        let (joiner, middle, host) =
            (Device::new().await, Device::new().await, Device::new().await);
        let (joining, from_joiner) = pair_pair(&joiner, &middle).await;
        let (to_host, hosting) = pair_pair(&middle, &host).await;
        let relay = async move {
            let (mut left, mut right) = (from_joiner.stream, to_host.stream);
            let _ = tokio::io::copy_bidirectional(&mut left, &mut right).await;
        };
        let offered = welcome(&host);
        let me = info(&joiner, "Lab PC");
        let (hosted, joined, ()) = tokio::join!(
            hosting.host("042917", host.id(), &offered, || true),
            joining.join("042917", &me),
            relay
        );
        assert!(matches!(hosted, Err(NetError::WrongCode)), "host: {:?}", hosted.err());
        assert!(matches!(joined, Err(NetError::WrongCode)), "joiner: {:?}", joined.err());
    }
}
