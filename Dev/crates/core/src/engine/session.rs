//! One open connection to one peer, from `Hello` to the end.

use super::{links::Out, Engine, Result};
use crate::engine::failed;
use selfecho_model::{
    clock::Stamp,
    entry::{Batch, DeviceInfo},
    id::DeviceId,
};
use selfecho_net::{
    control::{ControlConn, Frame, FrameReader, FrameWriter, Hello, BATCH_BYTES, PROTOCOL},
    NetError,
};
use selfecho_store::log::Applied;
use std::{
    collections::{HashMap, VecDeque},
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::mpsc::UnboundedReceiver,
    time::{sleep_until, timeout, Instant},
};

const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// A peer that does not confirm what it was sent in this time is gone, whatever TCP believes.
const CONFIRM_WITHIN: Duration = Duration::from_secs(15);
const PONG_WITHIN: Duration = Duration::from_secs(3);
const WORKED: Duration = Duration::from_secs(30);
/// Batches on their way at once. Keeps a long catch-up from filling the connection so far ahead
/// that the confirmation of the first is late.
const WINDOW: usize = 4;
/// Keeps a list of hashes well below the largest frame.
const FILES_AT_ONCE: usize = 10_000;

#[derive(Debug)]
#[allow(dead_code)] // The reasons are read through `Debug`, in the log.
enum End {
    /// The peer said goodbye, or this device did.
    Goodbye,
    Lost(String),
}

impl From<NetError> for End {
    fn from(e: NetError) -> Self {
        End::Lost(e.to_string())
    }
}

impl From<crate::api::SelfEchoError> for End {
    fn from(e: crate::api::SelfEchoError) -> Self {
        End::Lost(e.to_string())
    }
}

/// For a device that was removed while it was away: the only way it can learn of it.
pub async fn turn_away(conn: ControlConn, at: Stamp) {
    let (_, mut writer) = conn.split();
    if let Err(e) = writer.send(&Frame::Removed { at }).await {
        log::debug!("a removed device could not be told: {e}");
    }
    writer.close().await;
}

pub async fn run(engine: Arc<Engine>, conn: ControlConn, dialed_here: bool) {
    let peer = conn.peer;
    let began = Instant::now();
    let end = match talk(&engine, conn, dialed_here).await {
        Ok(end) | Err(end) => end,
    };
    log::debug!("connection to {peer:?} ended: {end:?}");
    // Also after a goodbye. Two devices that replaced each other's connection at the same moment
    // both said one, and neither would dial again. A peer that really left costs a few attempts.
    //
    // One that fails at once would fail again at once: only a connection that worked and broke
    // earns a fresh set of attempts.
    if matches!(end, End::Lost(_)) && began.elapsed() > WORKED {
        engine.connect(peer);
    } else if engine.is_peer(peer) {
        engine.keep_trying(peer);
    }
}

async fn talk(
    engine: &Arc<Engine>,
    conn: ControlConn,
    dialed_here: bool,
) -> std::result::Result<End, End> {
    let peer = conn.peer;
    let ip = conn.address.ip();
    let (mut reader, mut writer) = conn.split();
    writer.send(&Frame::Hello(engine.hello()?)).await?;
    let theirs = match timeout(HELLO_WITHIN, reader.next()).await {
        Ok(frame) => match frame? {
            Some(Frame::Hello(hello)) => hello,
            Some(Frame::Removed { at }) => return removed(engine, at),
            Some(_) => return Err(End::Lost("it did not introduce itself".into())),
            None => return Err(End::Lost("it closed the connection".into())),
        },
        Err(_) => return Err(NetError::TimedOut.into()),
    };
    if theirs.device.id != peer {
        return Err(End::Lost("it introduced itself as another device".into()));
    }
    if Some(theirs.group) != engine.store.group().map_err(failed)? {
        return Err(End::Lost("it belongs to another group".into()));
    }

    let address = SocketAddr::new(ip, theirs.port);
    let Some((id, out)) = engine.register(peer, address, dialed_here) else {
        let _ = writer.send(&Frame::Bye).await;
        return Ok(End::Goodbye);
    };
    let _registered = Registered { engine, peer, id, address };
    engine.confirmed(peer, &theirs.have)?;
    engine.link_up(peer, address);

    // Read and written at the same time: two devices that both catch up the other would otherwise
    // each wait for the other to read.
    tokio::select! {
        end = read(engine, peer, &mut reader) => end,
        end = write(engine, peer, writer, out, theirs) => end,
    }
}

struct Registered<'a> {
    engine: &'a Arc<Engine>,
    peer: DeviceId,
    id: u64,
    address: SocketAddr,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        if self.engine.unregister(self.peer, self.id) {
            self.engine.link_down(self.peer, self.address);
        }
    }
}

/// A device that has not yet heard that this one joined again still sends the old removal.
fn removed(engine: &Arc<Engine>, at: Stamp) -> std::result::Result<End, End> {
    if engine.store.added_at(engine.me).map_err(failed)?.is_some_and(|added| added > at) {
        return Err(End::Lost("it does not know that this device joined again".into()));
    }
    engine.left_the_group();
    Ok(End::Goodbye)
}

async fn read(
    engine: &Arc<Engine>,
    peer: DeviceId,
    reader: &mut FrameReader,
) -> std::result::Result<End, End> {
    loop {
        let Some(frame) = reader.next().await? else {
            return Err(End::Lost("it closed the connection".into()));
        };
        match frame {
            Frame::Entries(batch) => {
                let author = batch.author;
                match engine.store.apply(&batch).map_err(failed)? {
                    Applied::New(entries) => {
                        engine.tell(peer, Out::PeerHas { author, upto: batch.upto });
                        engine.tell(peer, Out::Receipt { author, upto: batch.upto });
                        engine.confirmed(peer, &vec![(author, batch.upto)])?;
                        engine.arrived(&entries)?;
                    }
                    Applied::Gap { have } => engine.tell(peer, Out::Ask { author, after: have }),
                }
            }
            Frame::Have(have) => {
                engine.confirmed(peer, &have)?;
                engine.tell(peer, Out::Confirmed(have));
            }
            Frame::Need { author, after } => engine.tell(peer, Out::Rewind { author, after }),
            Frame::Files(hashes) => engine.peer_files(peer, &hashes)?,
            Frame::FilesChanged { added, removed } => {
                engine.peer_files_changed(peer, &added, &removed)?;
            }
            Frame::Ping => engine.tell(peer, Out::Answer),
            Frame::Pong => engine.tell(peer, Out::Alive),
            Frame::Bye => return Ok(End::Goodbye),
            Frame::Removed { at } => return removed(engine, at),
            Frame::Hello(_) => return Err(End::Lost("it introduced itself twice".into())),
        }
    }
}

async fn write(
    engine: &Arc<Engine>,
    peer: DeviceId,
    mut writer: FrameWriter,
    mut out: UnboundedReceiver<Out>,
    theirs: Hello,
) -> std::result::Result<End, End> {
    let mut progress = Progress { has: theirs.have.into_iter().collect(), sent: VecDeque::new() };
    let mut deadline: Option<Instant> = None;
    // Registered before this is read, so a file that arrives meanwhile is reported after it.
    let held = engine.store.held().map_err(failed)?;
    let (first, more) = held.split_at(held.len().min(FILES_AT_ONCE));
    writer.send(&Frame::Files(first.to_vec())).await?;
    for added in more.chunks(FILES_AT_ONCE) {
        writer.send(&Frame::FilesChanged { added: added.to_vec(), removed: Vec::new() }).await?;
    }
    loop {
        if progress.sent.len() < WINDOW {
            if let Some(batch) = progress.next(engine)? {
                // Perhaps removed by the very entries that are due: nothing after that is for it.
                if !engine.is_peer(peer) {
                    return dismiss(engine, peer, writer).await;
                }
                progress.sent.push_back((batch.author, batch.upto));
                progress.raise(batch.author, batch.upto);
                writer.send(&Frame::Entries(batch)).await?;
                deadline = Some(Instant::now() + CONFIRM_WITHIN);
                // Receipts for the peer's own batches must not wait for the end of ours.
                match out.try_recv() {
                    Ok(next) => {
                        match step(next, &mut progress, &mut deadline, &mut writer).await? {
                            Step::Go => continue,
                            Step::Dismiss => return dismiss(engine, peer, writer).await,
                            Step::Close => return close(writer).await,
                        }
                    }
                    Err(_) => continue,
                }
            }
        }
        let next = tokio::select! {
            next = out.recv() => next,
            () = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                return Err(NetError::TimedOut.into());
            }
        };
        match next {
            None => return close(writer).await,
            Some(next) => match step(next, &mut progress, &mut deadline, &mut writer).await? {
                Step::Go => {}
                Step::Dismiss => return dismiss(engine, peer, writer).await,
                Step::Close => return close(writer).await,
            },
        }
    }
}

enum Step {
    Go,
    Dismiss,
    Close,
}

async fn step(
    out: Out,
    progress: &mut Progress,
    deadline: &mut Option<Instant>,
    writer: &mut FrameWriter,
) -> std::result::Result<Step, NetError> {
    match out {
        Out::Log => {}
        Out::PeerHas { author, upto } => progress.raise(author, upto),
        Out::Confirmed(have) => {
            for (author, upto) in have {
                progress.raise(author, upto);
                progress.sent.retain(|(a, sent)| *a != author || *sent > upto);
            }
            *deadline = (!progress.sent.is_empty()).then(|| Instant::now() + CONFIRM_WITHIN);
        }
        Out::Rewind { author, after } => {
            progress.has.insert(author, after);
            progress.sent.retain(|(a, _)| *a != author);
            *deadline = (!progress.sent.is_empty()).then(|| Instant::now() + CONFIRM_WITHIN);
        }
        Out::Ask { author, after } => writer.send(&Frame::Need { author, after }).await?,
        Out::Receipt { author, upto } => writer.send(&Frame::Have(vec![(author, upto)])).await?,
        Out::Files { added, removed } => {
            writer.send(&Frame::FilesChanged { added, removed }).await?;
        }
        Out::Probe => {
            writer.send(&Frame::Ping).await?;
            let soon = Instant::now() + PONG_WITHIN;
            *deadline = Some(deadline.map_or(soon, |d| d.min(soon)));
        }
        Out::Alive => {
            *deadline = (!progress.sent.is_empty()).then(|| Instant::now() + CONFIRM_WITHIN);
        }
        Out::Answer => writer.send(&Frame::Pong).await?,
        Out::Dismiss => return Ok(Step::Dismiss),
        Out::Close => return Ok(Step::Close),
    }
    Ok(Step::Go)
}

async fn close(mut writer: FrameWriter) -> std::result::Result<End, End> {
    writer.send(&Frame::Bye).await?;
    writer.close().await;
    Ok(End::Goodbye)
}

async fn dismiss(
    engine: &Arc<Engine>,
    peer: DeviceId,
    mut writer: FrameWriter,
) -> std::result::Result<End, End> {
    // `None` when it is this device that left: then the peer is told nothing.
    if let Some(at) = engine.removed_at(peer) {
        writer.send(&Frame::Removed { at }).await?;
        log::debug!("{peer:?} was told that it was removed");
    }
    writer.close().await;
    Ok(End::Goodbye)
}

/// How far the peer has each log, counting what is on its way to it.
struct Progress {
    has: HashMap<DeviceId, u64>,
    /// Sent and not confirmed, oldest first.
    sent: VecDeque<(DeviceId, u64)>,
}

impl Progress {
    fn raise(&mut self, author: DeviceId, upto: u64) {
        let has = self.has.entry(author).or_default();
        *has = (*has).max(upto);
    }

    fn next(&self, engine: &Engine) -> Result<Option<Batch>> {
        for (author, upto) in engine.store.have().map_err(failed)? {
            let after = self.has.get(&author).copied().unwrap_or(0);
            if upto > after {
                return engine.store.batch_after(author, after, BATCH_BYTES).map_err(failed);
            }
        }
        Ok(None)
    }
}

impl Engine {
    pub(super) fn hello(&self) -> Result<Hello> {
        Ok(Hello {
            protocol: PROTOCOL,
            group: self.store.group().map_err(failed)?.ok_or_else(|| failed("no group"))?,
            device: DeviceInfo { id: self.me, name: self.name()?, platform: self.platform },
            port: self.state().online.as_ref().map(|o| o.port).ok_or_else(|| failed("paused"))?,
            have: self.store.have().map_err(failed)?,
        })
    }
}
