//! Bonjour through `dns_sd.h`, which libSystem carries on macOS and iOS.
//!
//! Every operation shares one daemon connection (`kDNSServiceFlagsShareConnection`), so the
//! worker thread sleeps in `poll(2)` on two descriptors: that connection and a wake-up socket for
//! commands. Callbacks only copy their arguments into a queue; the worker acts on the queue after
//! `DNSServiceProcessResult` returns, so no reference is ever created or deallocated inside a
//! callback, and a callback's context is a plain operation number rather than a pointer.

use crate::devices::{Devices, InstanceKey};
use crate::{txt, Announcement, DiscoveryError, Sighting, SERVICE};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::{mem, ptr};

type ServiceRef = *mut c_void;
type RecordRef = *mut c_void;
type Flags = u32;
type ErrorCode = i32;

const FLAG_ADD: Flags = 0x2;
const FLAG_SHARE_CONNECTION: Flags = 0x4000;
const INTERFACE_ANY: u32 = 0;
const PROTOCOL_IPV4_IPV6: u32 = 0x01 | 0x02;

const ERR_UNKNOWN: ErrorCode = -65537;
const ERR_BAD_PARAM: ErrorCode = -65540;
const ERR_NO_SUCH_RECORD: ErrorCode = -65554;
const ERR_SERVICE_NOT_RUNNING: ErrorCode = -65563;
const ERR_DEFUNCT_CONNECTION: ErrorCode = -65569;
const ERR_POLICY_DENIED: ErrorCode = -65570;

// <sys/poll.h> and <sys/socket.h> on Darwin.
const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;
const AF_INET: u8 = 2;
const AF_INET6: u8 = 30;

type RegisterReply = unsafe extern "C" fn(
    ServiceRef,
    Flags,
    ErrorCode,
    *const c_char,
    *const c_char,
    *const c_char,
    *mut c_void,
);
type BrowseReply = unsafe extern "C" fn(
    ServiceRef,
    Flags,
    u32,
    ErrorCode,
    *const c_char,
    *const c_char,
    *const c_char,
    *mut c_void,
);
type ResolveReply = unsafe extern "C" fn(
    ServiceRef,
    Flags,
    u32,
    ErrorCode,
    *const c_char,
    *const c_char,
    u16,
    u16,
    *const u8,
    *mut c_void,
);
type AddrInfoReply = unsafe extern "C" fn(
    ServiceRef,
    Flags,
    u32,
    ErrorCode,
    *const c_char,
    *const u8,
    u32,
    *mut c_void,
);

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

extern "C" {
    fn DNSServiceCreateConnection(sd: *mut ServiceRef) -> ErrorCode;
    fn DNSServiceRefSockFD(sd: ServiceRef) -> c_int;
    fn DNSServiceProcessResult(sd: ServiceRef) -> ErrorCode;
    fn DNSServiceRefDeallocate(sd: ServiceRef);
    fn DNSServiceRegister(
        sd: *mut ServiceRef,
        flags: Flags,
        interface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port: u16,
        txt_len: u16,
        txt: *const c_void,
        reply: Option<RegisterReply>,
        context: *mut c_void,
    ) -> ErrorCode;
    fn DNSServiceUpdateRecord(
        sd: ServiceRef,
        record: RecordRef,
        flags: Flags,
        rdlen: u16,
        rdata: *const c_void,
        ttl: u32,
    ) -> ErrorCode;
    fn DNSServiceBrowse(
        sd: *mut ServiceRef,
        flags: Flags,
        interface: u32,
        regtype: *const c_char,
        domain: *const c_char,
        reply: BrowseReply,
        context: *mut c_void,
    ) -> ErrorCode;
    fn DNSServiceResolve(
        sd: *mut ServiceRef,
        flags: Flags,
        interface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        reply: ResolveReply,
        context: *mut c_void,
    ) -> ErrorCode;
    fn DNSServiceGetAddrInfo(
        sd: *mut ServiceRef,
        flags: Flags,
        interface: u32,
        protocol: u32,
        hostname: *const c_char,
        reply: AddrInfoReply,
        context: *mut c_void,
    ) -> ErrorCode;
    fn poll(fds: *mut PollFd, nfds: c_uint, timeout: c_int) -> c_int;
}

fn refused(code: ErrorCode) -> DiscoveryError {
    match code {
        ERR_POLICY_DENIED => DiscoveryError::NotAllowed,
        code => DiscoveryError::System { code },
    }
}

fn os_failure(error: std::io::Error) -> DiscoveryError {
    DiscoveryError::System { code: error.raw_os_error().unwrap_or(ERR_UNKNOWN) }
}

enum Command {
    Announce(Announcement, Sender<Result<(), DiscoveryError>>),
    Stop,
}

pub struct System {
    commands: Sender<Command>,
    wake: UnixStream,
    thread: Option<JoinHandle<()>>,
}

impl System {
    pub fn start(
        me: Announcement,
        seen: Box<dyn FnMut(Sighting) + Send>,
    ) -> Result<Self, DiscoveryError> {
        let (wake, woken) = UnixStream::pair().map_err(os_failure)?;
        wake.set_nonblocking(true).map_err(os_failure)?;
        woken.set_nonblocking(true).map_err(os_failure)?;
        let (commands, received) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("selfecho-discovery".into())
            .spawn(move || {
                let mut worker = Worker::new(me, seen, woken, received);
                let result = worker.connect();
                let connected = result.is_ok();
                // `start` waits for this answer, so it cannot be lost.
                let _ = ready.send(result);
                if connected {
                    worker.run();
                }
            })
            .map_err(os_failure)?;
        match started.recv() {
            Ok(Ok(())) => Ok(Self { commands, wake, thread: Some(thread) }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(DiscoveryError::System { code: ERR_UNKNOWN })
            }
        }
    }

    pub fn announce(&self, me: Announcement) -> Result<(), DiscoveryError> {
        let gone = DiscoveryError::System { code: ERR_SERVICE_NOT_RUNNING };
        let (reply, answer) = mpsc::channel();
        self.commands.send(Command::Announce(me, reply)).map_err(|_| gone.clone())?;
        self.wake();
        answer.recv().map_err(|_| gone)?
    }

    fn wake(&self) {
        // A full socket already holds a pending wake-up, which is all a byte means.
        let _ = (&self.wake).write(&[1]);
    }
}

impl Drop for System {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        self.wake();
        // The worker itself can be the last to let go, from inside its callback. It cannot wait for
        // itself, and stops by the command above.
        let others = self.thread.take().filter(|t| t.thread().id() != std::thread::current().id());
        if let Some(thread) = others {
            // A panic on the worker has printed its message already, and Drop cannot return it.
            let _ = thread.join();
        }
    }
}

fn is_local(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host.ends_with(".local")
}

enum Event {
    Register {
        op: u64,
        err: ErrorCode,
    },
    Browse {
        op: u64,
        flags: Flags,
        interface: u32,
        err: ErrorCode,
        name: Option<String>,
        domain: Option<String>,
    },
    Resolve {
        op: u64,
        err: ErrorCode,
        host: Option<String>,
        port: u16,
        txt: Vec<u8>,
    },
    Address {
        op: u64,
        flags: Flags,
        interface: u32,
        err: ErrorCode,
        address: Option<(IpAddr, u32)>,
    },
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static LOST: Cell<bool> = const { Cell::new(false) };
}

fn record(make: impl FnOnce() -> Event) {
    let recorded = panic::catch_unwind(AssertUnwindSafe(|| {
        let event = make();
        EVENTS.with(|queue| queue.borrow_mut().push(event));
    }));
    if recorded.is_err() {
        LOST.with(|lost| lost.set(true));
    }
}

/// # Safety
/// `text` is null or a NUL-terminated string valid for the duration of the call.
unsafe fn copy_text(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: non-null, and the caller guarantees termination and validity.
    unsafe { CStr::from_ptr(text) }.to_str().ok().map(str::to_owned)
}

/// # Safety
/// `address` is null or points to a `struct sockaddr` whose `sa_len` bytes are readable.
unsafe fn copy_address(address: *const u8) -> Option<(IpAddr, u32)> {
    if address.is_null() {
        return None;
    }
    // SAFETY: every BSD sockaddr starts with the bytes `sa_len` and `sa_family`.
    let (len, family) = unsafe { (*address, *address.add(1)) };
    match family {
        AF_INET if len >= 8 => {
            // SAFETY: `sa_len` says at least 8 bytes; sockaddr_in keeps its address at 4..8.
            let ip: [u8; 4] = unsafe { ptr::read_unaligned(address.add(4).cast()) };
            Some((IpAddr::V4(Ipv4Addr::from(ip)), 0))
        }
        AF_INET6 if len >= 28 => {
            // SAFETY: `sa_len` says at least 28 bytes; sockaddr_in6 keeps its address at 8..24
            // and its scope id, in host order, at 24..28.
            let (ip, scope): ([u8; 16], u32) = unsafe {
                (
                    ptr::read_unaligned(address.add(8).cast()),
                    ptr::read_unaligned(address.add(24).cast()),
                )
            };
            Some((IpAddr::V6(Ipv6Addr::from(ip)), scope))
        }
        _ => None,
    }
}

unsafe extern "C" fn on_register(
    _sd: ServiceRef,
    _flags: Flags,
    err: ErrorCode,
    _name: *const c_char,
    _regtype: *const c_char,
    _domain: *const c_char,
    context: *mut c_void,
) {
    record(|| Event::Register { op: context as u64, err });
}

unsafe extern "C" fn on_browse(
    _sd: ServiceRef,
    flags: Flags,
    interface: u32,
    err: ErrorCode,
    name: *const c_char,
    _regtype: *const c_char,
    domain: *const c_char,
    context: *mut c_void,
) {
    record(|| Event::Browse {
        op: context as u64,
        flags,
        interface,
        err,
        // SAFETY: dns_sd passes NUL-terminated strings, valid during the callback, or null.
        name: unsafe { copy_text(name) },
        // SAFETY: as above.
        domain: unsafe { copy_text(domain) },
    });
}

unsafe extern "C" fn on_resolve(
    _sd: ServiceRef,
    _flags: Flags,
    _interface: u32,
    err: ErrorCode,
    _fullname: *const c_char,
    host: *const c_char,
    port: u16,
    txt_len: u16,
    txt: *const u8,
    context: *mut c_void,
) {
    record(|| Event::Resolve {
        op: context as u64,
        err,
        // SAFETY: dns_sd passes NUL-terminated strings, valid during the callback, or null.
        host: unsafe { copy_text(host) },
        port: u16::from_be(port),
        txt: if txt.is_null() {
            Vec::new()
        } else {
            // SAFETY: dns_sd passes `txt_len` readable bytes at `txt`, valid during the callback.
            unsafe { std::slice::from_raw_parts(txt, usize::from(txt_len)) }.to_vec()
        },
    });
}

unsafe extern "C" fn on_address(
    _sd: ServiceRef,
    flags: Flags,
    interface: u32,
    err: ErrorCode,
    _hostname: *const c_char,
    address: *const u8,
    _ttl: u32,
    context: *mut c_void,
) {
    record(|| Event::Address {
        op: context as u64,
        flags,
        interface,
        err,
        // SAFETY: on success dns_sd passes a complete sockaddr, valid during the callback.
        address: if err == 0 { unsafe { copy_address(address) } } else { None },
    });
}

/// The shared daemon connection and the operations on it. Deallocating the primary reference
/// also frees every subordinate one (dns_sd.h, kDNSServiceFlagsShareConnection note 4), so a
/// subordinate is deallocated only when cancelled on its own, never after the primary.
struct Connection {
    primary: ServiceRef,
    operations: HashMap<u64, ServiceRef>,
}

impl Connection {
    fn open() -> Result<Self, ErrorCode> {
        let mut primary = ptr::null_mut();
        // SAFETY: `primary` is a valid out-pointer, written only on success.
        let err = unsafe { DNSServiceCreateConnection(&mut primary) };
        if err != 0 {
            return Err(err);
        }
        Ok(Self { primary, operations: HashMap::new() })
    }

    fn fd(&self) -> c_int {
        // SAFETY: `primary` is live until `self` drops.
        unsafe { DNSServiceRefSockFD(self.primary) }
    }

    fn process(&self) -> ErrorCode {
        // SAFETY: `primary` is live, and only the worker thread touches the connection.
        unsafe { DNSServiceProcessResult(self.primary) }
    }

    /// `call` receives a copy of the primary reference, which dns_sd turns into the operation's.
    fn start(
        &mut self,
        op: u64,
        call: impl FnOnce(*mut ServiceRef) -> ErrorCode,
    ) -> Result<(), ErrorCode> {
        let mut operation = self.primary;
        let err = call(&mut operation);
        if err != 0 {
            return Err(err);
        }
        self.operations.insert(op, operation);
        Ok(())
    }

    fn get(&self, op: u64) -> Option<ServiceRef> {
        self.operations.get(&op).copied()
    }

    fn cancel(&mut self, op: u64) {
        if let Some(operation) = self.operations.remove(&op) {
            // SAFETY: started on this live connection and now out of the map, so deallocated
            // exactly once; the worker never runs this inside a callback.
            unsafe { DNSServiceRefDeallocate(operation) };
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.operations.clear();
        // SAFETY: `primary` is live; this frees it and every operation still on it, none of which
        // is touched again.
        unsafe { DNSServiceRefDeallocate(self.primary) };
    }
}

fn context(op: u64) -> *mut c_void {
    op as usize as *mut c_void
}

enum Operation {
    Register,
    Browse,
    Resolve(InstanceKey),
    Address(InstanceKey),
}

struct InstanceOps {
    resolve: u64,
    /// The address query and the host it asks for.
    address: Option<(u64, String)>,
}

const FIRST_RETRY: Duration = Duration::from_millis(250);
const LAST_RETRY: Duration = Duration::from_secs(30);
/// Results handled before reporting even if the daemon keeps sending, so a flood cannot starve
/// commands or sightings.
const MAX_BATCH: usize = 256;

struct Worker {
    me: Announcement,
    seen: Box<dyn FnMut(Sighting) + Send>,
    woken: UnixStream,
    commands: Receiver<Command>,
    connection: Option<Connection>,
    operations: HashMap<u64, Operation>,
    register: Option<u64>,
    instances: HashMap<InstanceKey, InstanceOps>,
    devices: Devices,
    next_op: u64,
    revision: u32,
    retry_at: Option<Instant>,
    backoff: Duration,
}

impl Worker {
    fn new(
        me: Announcement,
        seen: Box<dyn FnMut(Sighting) + Send>,
        woken: UnixStream,
        commands: Receiver<Command>,
    ) -> Self {
        Self {
            devices: Devices::new(me.id),
            me,
            seen,
            woken,
            commands,
            connection: None,
            operations: HashMap::new(),
            register: None,
            instances: HashMap::new(),
            next_op: 1,
            revision: 0,
            retry_at: None,
            backoff: FIRST_RETRY,
        }
    }

    fn connect(&mut self) -> Result<(), DiscoveryError> {
        self.connection = Some(Connection::open().map_err(refused)?);
        let started = self.start_register().and_then(|()| self.start_browse());
        if started.is_err() {
            self.disconnect();
        }
        started
    }

    fn disconnect(&mut self) {
        self.connection = None;
        self.operations.clear();
        self.instances.clear();
        self.register = None;
        self.devices.clear();
    }

    fn start(
        &mut self,
        what: Operation,
        call: impl FnOnce(*mut ServiceRef, *mut c_void) -> ErrorCode,
    ) -> Result<u64, DiscoveryError> {
        let Some(connection) = self.connection.as_mut() else {
            return Err(DiscoveryError::System { code: ERR_SERVICE_NOT_RUNNING });
        };
        let op = self.next_op;
        self.next_op += 1;
        connection.start(op, |sd| call(sd, context(op))).map_err(refused)?;
        self.operations.insert(op, what);
        Ok(op)
    }

    fn start_register(&mut self) -> Result<(), DiscoveryError> {
        let name = CString::new(txt::fit_name(&self.me.name))
            .map_err(|_| DiscoveryError::System { code: ERR_BAD_PARAM })?;
        let regtype =
            CString::new(SERVICE).map_err(|_| DiscoveryError::System { code: ERR_BAD_PARAM })?;
        let revision = self.next_revision();
        let record = txt::encode(&self.me.id, self.me.platform, self.me.accepting, revision);
        let port = self.me.port.to_be();
        let op = self.start(Operation::Register, |sd, context| {
            // SAFETY: `sd` holds a copy of the live primary; the strings and the record outlive
            // the call, which copies them; the callback matches `DNSServiceRegisterReply`.
            unsafe {
                DNSServiceRegister(
                    sd,
                    FLAG_SHARE_CONNECTION,
                    INTERFACE_ANY,
                    name.as_ptr(),
                    regtype.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    port,
                    record.len() as u16,
                    record.as_ptr().cast(),
                    Some(on_register),
                    context,
                )
            }
        })?;
        self.register = Some(op);
        Ok(())
    }

    fn start_browse(&mut self) -> Result<(), DiscoveryError> {
        let regtype =
            CString::new(SERVICE).map_err(|_| DiscoveryError::System { code: ERR_BAD_PARAM })?;
        self.start(Operation::Browse, |sd, context| {
            // SAFETY: as in `start_register`, with a `DNSServiceBrowseReply`.
            unsafe {
                DNSServiceBrowse(
                    sd,
                    FLAG_SHARE_CONNECTION,
                    INTERFACE_ANY,
                    regtype.as_ptr(),
                    ptr::null(),
                    on_browse,
                    context,
                )
            }
        })
        .map(drop)
    }

    fn start_resolve(&mut self, key: &InstanceKey) -> Result<u64, DiscoveryError> {
        let bad = |_| DiscoveryError::System { code: ERR_BAD_PARAM };
        let name = CString::new(key.name.as_str()).map_err(bad)?;
        let domain = CString::new(key.domain.as_str()).map_err(bad)?;
        let regtype = CString::new(SERVICE).map_err(bad)?;
        let interface = key.interface;
        self.start(Operation::Resolve(key.clone()), |sd, context| {
            // SAFETY: as in `start_register`, with a `DNSServiceResolveReply`.
            unsafe {
                DNSServiceResolve(
                    sd,
                    FLAG_SHARE_CONNECTION,
                    interface,
                    name.as_ptr(),
                    regtype.as_ptr(),
                    domain.as_ptr(),
                    on_resolve,
                    context,
                )
            }
        })
    }

    fn start_address(&mut self, key: &InstanceKey, host: &str) -> Result<u64, DiscoveryError> {
        let hostname =
            CString::new(host).map_err(|_| DiscoveryError::System { code: ERR_BAD_PARAM })?;
        let interface = key.interface;
        self.start(Operation::Address(key.clone()), |sd, context| {
            // SAFETY: as in `start_register`, with a `DNSServiceGetAddrInfoReply`.
            unsafe {
                DNSServiceGetAddrInfo(
                    sd,
                    FLAG_SHARE_CONNECTION,
                    interface,
                    PROTOCOL_IPV4_IPV6,
                    hostname.as_ptr(),
                    on_address,
                    context,
                )
            }
        })
    }

    fn next_revision(&mut self) -> u32 {
        self.revision = self.revision.wrapping_add(1);
        self.revision
    }

    fn cancel(&mut self, op: u64) {
        self.operations.remove(&op);
        if let Some(connection) = self.connection.as_mut() {
            connection.cancel(op);
        }
    }

    fn run(&mut self) {
        loop {
            let mut fds = vec![PollFd { fd: self.woken.as_raw_fd(), events: POLLIN, revents: 0 }];
            if let Some(connection) = &self.connection {
                fds.push(PollFd { fd: connection.fd(), events: POLLIN, revents: 0 });
            }
            let timeout = match self.retry_at {
                Some(at) => {
                    at.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128)
                        as c_int
                }
                None => -1,
            };
            // SAFETY: `fds` is a valid array of `fds.len()` pollfd structs for the call.
            let ready = unsafe { poll(fds.as_mut_ptr(), fds.len() as c_uint, timeout) };
            if ready < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == ErrorKind::Interrupted {
                    continue;
                }
                panic!("poll failed on the discovery thread: {error}");
            }
            if fds[0].revents != 0 && !self.handle_commands() {
                return;
            }
            if fds
                .get(1)
                .is_some_and(|fd| fd.revents & (POLLIN | POLLERR | POLLHUP | POLLNVAL) != 0)
            {
                self.process();
            }
            if self.retry_at.is_some_and(|at| Instant::now() >= at) {
                self.reconnect();
            }
        }
    }

    /// False when the worker should stop.
    fn handle_commands(&mut self) -> bool {
        let mut drained = [0u8; 64];
        while matches!((&self.woken).read(&mut drained), Ok(n) if n > 0) {}
        loop {
            match self.commands.try_recv() {
                Ok(Command::Announce(me, reply)) => {
                    let result = self.announce(me);
                    self.flush();
                    // `announce` waits for this reply, so it cannot be lost.
                    let _ = reply.send(result);
                }
                Ok(Command::Stop) | Err(mpsc::TryRecvError::Disconnected) => return false,
                Err(mpsc::TryRecvError::Empty) => return true,
            }
        }
    }

    /// While the daemon is unreachable the announcement is only stored; reconnecting announces it.
    fn announce(&mut self, me: Announcement) -> Result<(), DiscoveryError> {
        let old = mem::replace(&mut self.me, me);
        self.devices.set_me(self.me.id);
        let Some(connection) = &self.connection else {
            return Ok(());
        };
        let Some(register) = self.register.and_then(|op| connection.get(op).map(|sd| (op, sd)))
        else {
            return self.start_register();
        };
        if old.id != self.me.id || old.name != self.me.name || old.port != self.me.port {
            self.cancel(register.0);
            self.register = None;
            return self.start_register();
        }
        if old.accepting == self.me.accepting {
            return Ok(());
        }
        let revision = self.next_revision();
        let record = txt::encode(&self.me.id, self.me.platform, self.me.accepting, revision);
        // SAFETY: `register.1` is the live registration; a null record ref names its TXT record;
        // the record is copied before the call returns.
        let err = unsafe {
            DNSServiceUpdateRecord(
                register.1,
                ptr::null_mut(),
                0,
                record.len() as u16,
                record.as_ptr().cast(),
                0,
            )
        };
        if err != 0 {
            return Err(refused(err));
        }
        Ok(())
    }

    /// Handles everything the daemon has queued, then reports once. dns_sd's MoreComing flag is
    /// collective on a shared connection and can be left dangling by a cancelled operation
    /// (dns_sd.h, kDNSServiceFlagsShareConnection notes 1 and 2), so the socket itself says when
    /// a batch ends.
    fn process(&mut self) {
        for _ in 0..MAX_BATCH {
            let Some(connection) = &self.connection else {
                return;
            };
            let err = connection.process();
            let fd = connection.fd();
            self.apply_events();
            if err != 0 || LOST.with(|lost| lost.replace(false)) {
                return self.lose(err);
            }
            if !readable(fd) {
                break;
            }
        }
        self.flush();
    }

    fn apply_events(&mut self) {
        for event in EVENTS.with(|queue| mem::take(&mut *queue.borrow_mut())) {
            self.apply(event);
        }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Register { op, err } => {
                if err != 0 && self.operations.contains_key(&op) {
                    self.report(refused(err));
                }
            }
            Event::Browse { op, flags, interface, err, name, domain } => {
                if !matches!(self.operations.get(&op), Some(Operation::Browse)) {
                    return;
                }
                if err != 0 {
                    return self.report(refused(err));
                }
                // A name that is not UTF-8 was not announced by selfEcho.
                let (Some(name), Some(domain)) = (name, domain) else {
                    return;
                };
                let key = InstanceKey { name, domain, interface };
                if flags & FLAG_ADD != 0 {
                    if self.instances.contains_key(&key) {
                        return;
                    }
                    match self.start_resolve(&key) {
                        Ok(resolve) => {
                            self.devices.add(key.clone());
                            self.instances.insert(key, InstanceOps { resolve, address: None });
                        }
                        Err(error) => self.report(error),
                    }
                } else if let Some(ops) = self.instances.remove(&key) {
                    self.cancel(ops.resolve);
                    if let Some((address, _)) = ops.address {
                        self.cancel(address);
                    }
                    self.devices.remove(&key);
                }
            }
            Event::Resolve { op, err, host, port, txt } => {
                let Some(Operation::Resolve(key)) = self.operations.get(&op) else {
                    return;
                };
                let key = key.clone();
                if err != 0 {
                    return self.report(refused(err));
                }
                let peer = self.devices.resolved(&key, port, txt::parse(&txt));
                // Any other name would be asked of a DNS server outside this network.
                let wanted = host.filter(|host| peer && is_local(host));
                let Some(ops) = self.instances.get_mut(&key) else {
                    return;
                };
                if ops.address.as_ref().map(|(_, host)| host) == wanted.as_ref() {
                    return;
                }
                if let Some((address, _)) = ops.address.take() {
                    self.cancel(address);
                    self.devices.clear_addresses(&key);
                }
                let Some(host) = wanted else { return };
                match self.start_address(&key, &host) {
                    Ok(address) => {
                        if let Some(ops) = self.instances.get_mut(&key) {
                            ops.address = Some((address, host));
                        }
                    }
                    Err(error) => self.report(error),
                }
            }
            Event::Address { op, flags, interface, err, address } => {
                let Some(Operation::Address(key)) = self.operations.get(&op) else {
                    return;
                };
                let key = key.clone();
                if err == ERR_NO_SUCH_RECORD {
                    return;
                }
                if err != 0 {
                    return self.report(refused(err));
                }
                let Some((ip, scope)) = address else { return };
                let scope = if scope != 0 { scope } else { interface };
                self.devices.address(&key, ip, scope, flags & FLAG_ADD != 0);
            }
        }
    }

    fn report(&mut self, error: DiscoveryError) {
        (self.seen)(Sighting::Failed(error));
    }

    fn flush(&mut self) {
        for sighting in self.devices.changes() {
            (self.seen)(sighting);
        }
    }

    /// The daemon restarted, or iOS made the connection defunct while the app was suspended.
    /// Everything it told us is void, so every device goes down until it is seen again.
    fn lose(&mut self, err: ErrorCode) {
        self.disconnect();
        EVENTS.with(|queue| queue.borrow_mut().clear());
        self.flush();
        if !matches!(err, 0 | ERR_SERVICE_NOT_RUNNING | ERR_DEFUNCT_CONNECTION) {
            self.report(refused(err));
        }
        self.backoff = FIRST_RETRY;
        self.retry_at = Some(Instant::now() + self.backoff);
    }

    fn reconnect(&mut self) {
        match self.connect() {
            Ok(()) => {
                self.retry_at = None;
                self.backoff = FIRST_RETRY;
            }
            Err(error) => {
                if error != (DiscoveryError::System { code: ERR_SERVICE_NOT_RUNNING }) {
                    self.report(error);
                }
                self.backoff = (self.backoff * 2).min(LAST_RETRY);
                self.retry_at = Some(Instant::now() + self.backoff);
            }
        }
    }
}

fn readable(fd: c_int) -> bool {
    let mut probe = PollFd { fd, events: POLLIN, revents: 0 };
    // SAFETY: one valid pollfd for the duration of the call; a zero timeout never blocks.
    unsafe { poll(&mut probe, 1, 0) > 0 }
}
