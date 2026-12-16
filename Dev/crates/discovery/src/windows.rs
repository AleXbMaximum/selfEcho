//! DNS-SD through the Win32 API in dnsapi.dll, which Windows 10 and later carry.
//!
//! The system calls back on its thread-pool threads, and on the thread that cancels an operation
//! before the cancel call returns. A callback only copies what it was given into the worker's
//! queue. The worker owns all state, sleeps on that queue, and is the only caller of `seen`.
//!
//! What Windows 11 (build 26300) reports, as observed:
//! - A browse result carries the PTR record together with the instance's SRV, TXT, A and AAAA
//!   records, one result per interface that answered, but not which interface that was.
//! - A service that deregisters says goodbye with records of TTL 0, which a browse passes on, so
//!   the device is reported `Down`. Nothing reports a device that vanishes without a goodbye.
//! - A record that changes later, such as the TXT record a Mac updates when it opens pairing, is
//!   not passed to a browse; only announcements that carry the PTR record and answers to the
//!   browse's own queries are. A resolve asks again, so a peer's `accepting` is as of when it was
//!   last announced or resolved.
//! - The first result of a browse can come from the system's cache and be older than what follows.
//! - A name is split into labels at every dot, escaped or not, so an instance name cannot hold one.

use crate::devices::{is_link_local, Devices, InstanceKey};
use crate::txt::{self, Txt};
use crate::{Announcement, DiscoveryError, Sighting, SERVICE};
use std::collections::HashMap;
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::{mem, ptr, slice};
use windows_sys::Win32::Foundation::{
    GetLastError, DNS_REQUEST_PENDING, ERROR_CANCELLED, ERROR_INVALID_DATA, ERROR_OUTOFMEMORY,
    ERROR_SERVICE_NOT_ACTIVE,
};
use windows_sys::Win32::NetworkManagement::Dns::{
    DnsCharSetUnicode, DnsFree, DnsFreeRecordList, DnsServiceBrowse, DnsServiceBrowseCancel,
    DnsServiceConstructInstance, DnsServiceDeRegister, DnsServiceFreeInstance, DnsServiceRegister,
    DnsServiceResolve, DnsServiceResolveCancel, DNS_QUERY_REQUEST_VERSION1,
    DNS_QUERY_REQUEST_VERSION2, DNS_QUERY_RESULT, DNS_RECORDW, DNS_SERVICE_BROWSE_REQUEST,
    DNS_SERVICE_BROWSE_REQUEST_0, DNS_SERVICE_CANCEL, DNS_SERVICE_INSTANCE,
    DNS_SERVICE_REGISTER_REQUEST, DNS_SERVICE_RESOLVE_REQUEST, DNS_TYPE_A, DNS_TYPE_AAAA,
    DNS_TYPE_PTR, DNS_TYPE_SRV, DNS_TYPE_TEXT,
};
use windows_sys::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};

const DOMAIN: &str = "local";
/// Messages handled before reporting even if more keep coming, so a flood cannot starve `seen`.
const MAX_BATCH: usize = 256;

fn refused(code: u32) -> DiscoveryError {
    DiscoveryError::System { code: code as i32 }
}

/// The worker thread is not running, which happens only when it panicked.
fn gone() -> DiscoveryError {
    refused(ERROR_SERVICE_NOT_ACTIVE)
}

enum Message {
    Announce(Announcement, Sender<Result<(), DiscoveryError>>),
    Stop,
    Registered { op: u64, status: u32 },
    Browsed { op: u64, status: i32, records: Vec<Record> },
    Resolved { op: u64, status: u32, service: Option<Service> },
}

pub struct System {
    queue: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl System {
    pub fn start(
        me: Announcement,
        seen: Box<dyn FnMut(Sighting) + Send>,
    ) -> Result<Self, DiscoveryError> {
        let (queue, inbox) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let own_queue = queue.clone();
        let thread = thread::Builder::new()
            .name("selfecho-discovery".into())
            .spawn(move || {
                let mut worker = Worker::new(me, seen, own_queue, inbox);
                let result = worker.register().and_then(|()| worker.browse());
                if result.is_err() {
                    worker.stop();
                }
                // `start` waits for this answer, so it cannot be lost.
                let _ = ready.send(result);
                worker.run();
            })
            .map_err(|error| {
                error.raw_os_error().map_or_else(gone, |code| DiscoveryError::System { code })
            })?;
        match started.recv() {
            Ok(Ok(())) => Ok(Self { queue, thread: Some(thread) }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(gone())
            }
        }
    }

    pub fn announce(&self, me: Announcement) -> Result<(), DiscoveryError> {
        let (reply, answer) = mpsc::channel();
        self.queue.send(Message::Announce(me, reply)).map_err(|_| gone())?;
        answer.recv().map_err(|_| gone())?
    }
}

impl Drop for System {
    fn drop(&mut self) {
        let _ = self.queue.send(Message::Stop);
        // The worker itself can be the last to let go, from inside its callback. It cannot wait for
        // itself, and stops by the message above.
        let others = self.thread.take().filter(|t| t.thread().id() != thread::current().id());
        if let Some(thread) = others {
            // A panic on the worker has printed its message already, and Drop cannot return it.
            let _ = thread.join();
        }
    }
}

struct Record {
    name: String,
    ttl: u32,
    data: Data,
}

enum Data {
    /// The instance's full name.
    Ptr(String),
    Srv {
        host: String,
        port: u16,
    },
    Txt(Vec<String>),
    Address(IpAddr),
}

/// What a resolve found.
struct Service {
    host: Option<String>,
    port: u16,
    txt: Vec<String>,
    v4: Option<Ipv4Addr>,
    v6: Option<Ipv6Addr>,
    interface: u32,
}

/// What a callback is given as its context.
///
/// Each operation's `Pending` owns its context, request, cancel handle and the strings the request
/// points to, all on the heap, and frees them only after it has received the operation's last
/// callback. Which callback is last:
/// - Browse: "Canceling the query causes one further invocation of the browse callback, with
///   status ERROR_CANCELLED" (DnsServiceBrowseCancel). Its cancel handle "must remain valid until
///   the query is canceled" (DnsServiceBrowse).
/// - Resolve: its one callback, which is the result or, when it is cancelled first, ERROR_CANCELLED
///   (DnsServiceResolve; the ERROR_CANCELLED call is observed, DnsServiceResolveCancel does not
///   document it). A resolve for an instance that is gone did not call back within 20 seconds
///   (observed), so it is cancelled when the browse loses the instance or discovery stops.
/// - Register: one callback when the registration completes and one more "when the deregistration
///   is completed" (DnsServiceDeRegister), which takes "the DNS_SERVICE_REGISTER_REQUEST structure
///   that was used to register the service". A deregistration asked for before the first callback
///   fails with DNS_ERROR_RECORD_DOES_NOT_EXIST while the registration goes on (observed), so it
///   is asked for only after.
///
/// An operation whose cancel or deregistration the system refused may call back at any time, so
/// its `Pending` is leaked instead.
struct Context {
    op: u64,
    queue: Sender<Message>,
}

fn context_of(context: &Context) -> *mut c_void {
    ptr::from_ref(context).cast_mut().cast()
}

/// # Safety
/// `context` is the `Context` of an operation whose last callback has not returned yet.
unsafe fn reach(context: *const c_void) -> (u64, Sender<Message>) {
    // SAFETY: the caller's guarantee. Only this copy of the sender is used afterwards, so the
    // worker may free the context as soon as the message sent with it arrives.
    let context = unsafe { &*context.cast::<Context>() };
    (context.op, context.queue.clone())
}

/// # Safety
/// `text` is null or a NUL-terminated UTF-16 string valid for the duration of the call.
unsafe fn wide(text: *const u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let mut len = 0;
    // SAFETY: every unit up to the terminating NUL is readable.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: the `len` units before the NUL.
    String::from_utf16(unsafe { slice::from_raw_parts(text, len) }).ok()
}

fn terminated(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// # Safety
/// `list` is null or the first of a linked list of records the system returned.
unsafe fn copy_records(mut list: *const DNS_RECORDW) -> Vec<Record> {
    let mut out = Vec::new();
    while !list.is_null() {
        let record = list;
        // SAFETY (this block): `record` is a valid record of the list, read through the raw
        // pointer so that the TXT string array, longer than its declared one element, stays
        // within the allocation's provenance.
        unsafe {
            list = (*record).pNext;
            // DNS_RECORD_FLAGS: Section takes bits 0-1, Delete bit 2, CharSet bits 3-4.
            if ((*record).Flags.DW >> 3) & 0x3 != DnsCharSetUnicode as u32 {
                continue;
            }
            let data = match (*record).wType {
                DNS_TYPE_PTR => wide((*record).Data.PTR.pNameHost).map(Data::Ptr),
                DNS_TYPE_SRV => {
                    let srv = (*record).Data.SRV;
                    wide(srv.pNameTarget).map(|host| Data::Srv { host, port: srv.wPort })
                }
                DNS_TYPE_TEXT => {
                    let count = (*record).Data.TXT.dwStringCount as usize;
                    let strings = ptr::addr_of!((*record).Data.TXT.pStringArray).cast::<*mut u16>();
                    (0..count).map(|i| wide(*strings.add(i))).collect::<Option<_>>().map(Data::Txt)
                }
                // In memory, in network order.
                DNS_TYPE_A => Some(Data::Address(
                    Ipv4Addr::from((*record).Data.A.IpAddress.to_ne_bytes()).into(),
                )),
                DNS_TYPE_AAAA => Some(Data::Address(
                    Ipv6Addr::from((*record).Data.AAAA.Ip6Address.IP6Byte).into(),
                )),
                _ => None,
            };
            if let (Some(name), Some(data)) = (wide((*record).pName), data) {
                out.push(Record { name, ttl: (*record).dwTtl, data });
            }
        }
    }
    out
}

/// # Safety
/// `instance` is a valid instance the system returned.
unsafe fn copy_service(instance: *const DNS_SERVICE_INSTANCE) -> Service {
    // SAFETY (this block): the caller's guarantee; the key and value arrays hold
    // `dwPropertyCount` strings each, and the address pointers are null or valid.
    unsafe {
        let instance = &*instance;
        let count = instance.dwPropertyCount as usize;
        let txt = (0..count)
            .filter_map(|i| {
                let key = wide(*instance.keys.add(i))?;
                let value = wide(*instance.values.add(i))?;
                Some(format!("{key}={value}"))
            })
            .collect();
        Service {
            host: wide(instance.pszHostName),
            port: instance.wPort,
            txt,
            v4: (!instance.ip4Address.is_null())
                .then(|| Ipv4Addr::from((*instance.ip4Address).to_ne_bytes())),
            v6: (!instance.ip6Address.is_null())
                .then(|| Ipv6Addr::from((*instance.ip6Address).IP6Byte)),
            interface: instance.dwInterfaceIndex,
        }
    }
}

unsafe extern "system" fn on_browse(context: *const c_void, results: *mut DNS_QUERY_RESULT) {
    // SAFETY: the context of a browse that has not called back for the last time.
    let (op, queue) = unsafe { reach(context) };
    // SAFETY: the system passes a valid result for the duration of the call.
    let results = unsafe { &*results };
    // The service API returns wide-character records; windows-sys declares the narrow type.
    let list = results.pQueryRecords.cast::<DNS_RECORDW>();
    // SAFETY: the list the system returned with this result.
    let records = unsafe { copy_records(list) };
    if !list.is_null() {
        // SAFETY: "Applications must free returned RR sets with the DnsRecordListFree function"
        // (DNS_QUERY_RESULT), which windns.h defines as DnsFree with DnsFreeRecordList.
        unsafe { DnsFree(list.cast(), DnsFreeRecordList) };
    }
    // Nobody receives once the worker has ended, which only an operation it leaked can outlive.
    let _ = queue.send(Message::Browsed { op, status: results.QueryStatus, records });
}

unsafe extern "system" fn on_resolve(
    status: u32,
    context: *const c_void,
    instance: *const DNS_SERVICE_INSTANCE,
) {
    // SAFETY: the context of a resolve that has not called back yet.
    let (op, queue) = unsafe { reach(context) };
    let service = (!instance.is_null()).then(|| {
        // SAFETY: a valid instance, which the callee must free ("you are responsible for freeing
        // the data using DnsServiceFreeInstance").
        unsafe {
            let service = copy_service(instance);
            DnsServiceFreeInstance(instance);
            service
        }
    });
    // As in `on_browse`.
    let _ = queue.send(Message::Resolved { op, status, service });
}

unsafe extern "system" fn on_register(
    status: u32,
    context: *const c_void,
    instance: *const DNS_SERVICE_INSTANCE,
) {
    // SAFETY: the context of a registration that has not called back for the last time.
    let (op, queue) = unsafe { reach(context) };
    if !instance.is_null() {
        // SAFETY: a copy the callee must free, as in `on_resolve`.
        unsafe { DnsServiceFreeInstance(instance) };
    }
    // As in `on_browse`.
    let _ = queue.send(Message::Registered { op, status });
}

/// The instance a registration announces, which its request points to.
struct Announced(*mut DNS_SERVICE_INSTANCE);

impl Drop for Announced {
    fn drop(&mut self) {
        // SAFETY: built by DnsServiceConstructInstance and freed only here.
        unsafe { DnsServiceFreeInstance(self.0) };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Registered, but the system has not said so yet.
    Probing,
    Active,
    Leaving,
}

/// See `Context` for why each field stays until the last callback.
struct Pending {
    _context: Box<Context>,
    kind: Kind,
}

enum Kind {
    Browse {
        _request: Box<DNS_SERVICE_BROWSE_REQUEST>,
        _name: Vec<u16>,
        cancel: Box<DNS_SERVICE_CANCEL>,
        cancelled: bool,
    },
    Resolve {
        _request: Box<DNS_SERVICE_RESOLVE_REQUEST>,
        _name: Vec<u16>,
        cancel: Box<DNS_SERVICE_CANCEL>,
        cancelled: bool,
        key: InstanceKey,
    },
    Register {
        request: Box<DNS_SERVICE_REGISTER_REQUEST>,
        _instance: Announced,
        phase: Phase,
    },
}

/// An instance as the browse and resolve results describe it.
#[derive(Default)]
struct Instance {
    /// The SRV target, whose A and AAAA records are the instance's addresses.
    host: Option<String>,
    port: Option<u16>,
    txt: Option<Option<Txt>>,
    resolve: Option<u64>,
}

struct Worker {
    me: Announcement,
    seen: Box<dyn FnMut(Sighting) + Send>,
    /// Copied into every operation's context.
    queue: Sender<Message>,
    inbox: Receiver<Message>,
    pending: HashMap<u64, Pending>,
    registration: Option<u64>,
    /// The registration no longer says what `me` says, and is replaced once it is gone.
    stale: bool,
    instances: HashMap<InstanceKey, Instance>,
    devices: Devices,
    next_op: u64,
    revision: u32,
    stopping: bool,
}

impl Worker {
    fn new(
        me: Announcement,
        seen: Box<dyn FnMut(Sighting) + Send>,
        queue: Sender<Message>,
        inbox: Receiver<Message>,
    ) -> Self {
        Self {
            devices: Devices::new(me.id),
            me,
            seen,
            queue,
            inbox,
            pending: HashMap::new(),
            registration: None,
            stale: false,
            instances: HashMap::new(),
            next_op: 1,
            revision: 0,
            stopping: false,
        }
    }

    fn context(&mut self) -> Box<Context> {
        let op = self.next_op;
        self.next_op += 1;
        Box::new(Context { op, queue: self.queue.clone() })
    }

    /// Ends once stopped and every operation has called back for the last time.
    fn run(&mut self) {
        while !(self.stopping && self.pending.is_empty()) {
            // The worker holds a sender itself, so the queue never disconnects.
            let Ok(message) = self.inbox.recv() else { return };
            self.handle(message);
            for _ in 0..MAX_BATCH {
                match self.inbox.try_recv() {
                    Ok(message) => self.handle(message),
                    Err(_) => break,
                }
            }
            if !self.stopping {
                for sighting in self.devices.changes() {
                    (self.seen)(sighting);
                }
            }
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Announce(me, reply) => {
                let result = self.announce(me);
                // `announce` waits for this reply, so it cannot be lost.
                let _ = reply.send(result);
            }
            Message::Stop => self.stop(),
            Message::Registered { op, status } => self.registered(op, status),
            Message::Browsed { op, status, records } => self.browsed(op, status, records),
            Message::Resolved { op, status, service } => self.resolved(op, status, service),
        }
    }

    fn report(&mut self, error: DiscoveryError) {
        if !self.stopping {
            (self.seen)(Sighting::Failed(error));
        }
    }

    fn register(&mut self) -> Result<(), DiscoveryError> {
        // A one-dot leader stands in for the dot that Windows cannot announce.
        let label = txt::fit_name(&self.me.name.replace('.', "\u{2024}"));
        let name = terminated(&format!("{label}.{SERVICE}.{DOMAIN}"));
        // The system answers for its own host name, so the instance names no address.
        let host = terminated(&format!("{}.{DOMAIN}", host_name()?));
        self.revision = self.revision.wrapping_add(1);
        let pairs = txt::pairs(&self.me.id, self.me.platform, self.me.accepting, self.revision);
        let keys: Vec<Vec<u16>> = pairs.iter().map(|(key, _)| terminated(key)).collect();
        let values: Vec<Vec<u16>> = pairs.iter().map(|(_, value)| terminated(value)).collect();
        let keys: Vec<*const u16> = keys.iter().map(|key| key.as_ptr()).collect();
        let values: Vec<*const u16> = values.iter().map(|value| value.as_ptr()).collect();
        // SAFETY: every string is NUL-terminated and outlives the call, which copies them into the
        // instance it returns; the arrays hold `pairs.len()` entries.
        let instance = unsafe {
            DnsServiceConstructInstance(
                name.as_ptr(),
                host.as_ptr(),
                ptr::null(),
                ptr::null(),
                self.me.port,
                0,
                0,
                pairs.len() as u32,
                keys.as_ptr(),
                values.as_ptr(),
            )
        };
        if instance.is_null() {
            // It only allocates: every argument is valid by construction.
            return Err(refused(ERROR_OUTOFMEMORY));
        }
        let instance = Announced(instance);
        let context = self.context();
        let request = Box::new(DNS_SERVICE_REGISTER_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1,
            InterfaceIndex: 0,
            pServiceInstance: instance.0,
            pRegisterCompletionCallback: Some(on_register),
            pQueryContext: context_of(&context),
            hCredentials: ptr::null_mut(),
            unicastEnabled: 0,
        });
        // SAFETY: the request, its instance and context stay in place until the last callback
        // (see `Context`); the cancel handle is optional and not wanted.
        let status = unsafe { DnsServiceRegister(&*request, ptr::null_mut()) };
        if status != DNS_REQUEST_PENDING as u32 {
            return Err(refused(status));
        }
        let op = context.op;
        let kind = Kind::Register { request, _instance: instance, phase: Phase::Probing };
        self.pending.insert(op, Pending { _context: context, kind });
        self.registration = Some(op);
        self.stale = false;
        Ok(())
    }

    fn browse(&mut self) -> Result<(), DiscoveryError> {
        let name = terminated(&format!("{SERVICE}.{DOMAIN}"));
        let context = self.context();
        let request = Box::new(DNS_SERVICE_BROWSE_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION2,
            InterfaceIndex: 0,
            QueryName: name.as_ptr(),
            Anonymous: DNS_SERVICE_BROWSE_REQUEST_0 { pBrowseCallbackV2: Some(on_browse) },
            pQueryContext: context_of(&context),
        });
        let mut cancel = Box::new(DNS_SERVICE_CANCEL { reserved: ptr::null_mut() });
        // SAFETY: the request, the name it points to, its context and the cancel handle stay in
        // place until the last callback (see `Context`).
        let status = unsafe { DnsServiceBrowse(&*request, &mut *cancel) };
        if status != DNS_REQUEST_PENDING {
            return Err(DiscoveryError::System { code: status });
        }
        let op = context.op;
        let kind = Kind::Browse { _request: request, _name: name, cancel, cancelled: false };
        self.pending.insert(op, Pending { _context: context, kind });
        Ok(())
    }

    fn resolve(&mut self, key: &InstanceKey) -> Result<u64, DiscoveryError> {
        let mut name = terminated(&format!("{}.{SERVICE}.{}", key.name, key.domain));
        let context = self.context();
        let request = Box::new(DNS_SERVICE_RESOLVE_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1,
            InterfaceIndex: key.interface,
            QueryName: name.as_mut_ptr(),
            pResolveCompletionCallback: Some(on_resolve),
            pQueryContext: context_of(&context),
        });
        let mut cancel = Box::new(DNS_SERVICE_CANCEL { reserved: ptr::null_mut() });
        // SAFETY: as in `browse`.
        let status = unsafe { DnsServiceResolve(&*request, &mut *cancel) };
        if status != DNS_REQUEST_PENDING {
            return Err(DiscoveryError::System { code: status });
        }
        let op = context.op;
        let kind = Kind::Resolve {
            _request: request,
            _name: name,
            cancel,
            cancelled: false,
            key: key.clone(),
        };
        self.pending.insert(op, Pending { _context: context, kind });
        Ok(op)
    }

    /// The last callback follows, during this call or soon after from a callback already running.
    fn cancel(&mut self, op: u64) {
        let Some(pending) = self.pending.get_mut(&op) else { return };
        let status = match &mut pending.kind {
            Kind::Browse { cancel, cancelled: cancelled @ false, .. } => {
                *cancelled = true;
                // SAFETY: the handle the browse filled in, still in place.
                unsafe { DnsServiceBrowseCancel(&**cancel) }
            }
            Kind::Resolve { cancel, cancelled: cancelled @ false, .. } => {
                *cancelled = true;
                // SAFETY: the handle the resolve filled in, still in place.
                unsafe { DnsServiceResolveCancel(&**cancel) }
            }
            _ => return,
        };
        if status != 0 {
            self.leak(op);
            self.report(DiscoveryError::System { code: status });
        }
    }

    /// For an operation that may still call back although it was told to stop.
    fn leak(&mut self, op: u64) {
        if let Some(pending) = self.pending.remove(&op) {
            mem::forget(pending);
        }
    }

    fn deregister(&mut self, op: u64) -> Result<(), DiscoveryError> {
        let Some(Pending { kind: Kind::Register { request, phase, .. }, .. }) =
            self.pending.get_mut(&op)
        else {
            return Ok(());
        };
        // SAFETY: the request that registered the service, unchanged and in place; "pCancel: Must
        // be nullptr".
        let status = unsafe { DnsServiceDeRegister(&**request, ptr::null_mut()) };
        if status == DNS_REQUEST_PENDING as u32 {
            *phase = Phase::Leaving;
            return Ok(());
        }
        // It stays announced until this process ends.
        self.leak(op);
        self.registration = None;
        Err(refused(status))
    }

    fn announce(&mut self, me: Announcement) -> Result<(), DiscoveryError> {
        if me == self.me {
            return Ok(());
        }
        self.me = me;
        self.devices.set_me(self.me.id);
        let Some(op) = self.registration else {
            return self.register();
        };
        self.stale = true;
        let active = matches!(
            self.pending.get(&op),
            Some(Pending { kind: Kind::Register { phase: Phase::Active, .. }, .. })
        );
        if !active {
            // Replaced when its pending callback arrives.
            return Ok(());
        }
        match self.deregister(op) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.register()?;
                Err(error)
            }
        }
    }

    fn registered(&mut self, op: u64, status: u32) {
        let Some(Pending { kind: Kind::Register { phase, .. }, .. }) = self.pending.get_mut(&op)
        else {
            return;
        };
        match *phase {
            Phase::Probing if status == 0 => {
                *phase = Phase::Active;
                if self.stopping || self.stale {
                    if let Err(error) = self.deregister(op) {
                        self.report(error);
                        self.replace();
                    }
                }
            }
            Phase::Active => {
                if status != 0 {
                    self.report(refused(status));
                }
            }
            Phase::Probing | Phase::Leaving => {
                self.pending.remove(&op);
                self.registration = None;
                if status != 0 {
                    self.report(refused(status));
                }
                self.replace();
            }
        }
    }

    /// Registers what `me` says once the registration that did not is gone.
    fn replace(&mut self) {
        if self.stale && !self.stopping && self.registration.is_none() {
            if let Err(error) = self.register() {
                self.report(error);
            }
        }
    }

    fn stop(&mut self) {
        self.stopping = true;
        let ops: Vec<u64> = self.pending.keys().copied().collect();
        for op in ops {
            match self.pending.get(&op).map(|pending| &pending.kind) {
                Some(Kind::Browse { .. } | Kind::Resolve { .. }) => self.cancel(op),
                Some(Kind::Register { phase: Phase::Active, .. }) => {
                    // Refused, it stays announced until this process ends; nobody is listening.
                    let _ = self.deregister(op);
                }
                // A registration still probing is withdrawn when its callback arrives.
                _ => {}
            }
        }
    }

    fn browsed(&mut self, op: u64, status: i32, records: Vec<Record>) {
        let Some(Pending { kind: Kind::Browse { cancelled, .. }, .. }) = self.pending.get(&op)
        else {
            return;
        };
        if status == ERROR_CANCELLED as i32 {
            let ours = *cancelled;
            self.pending.remove(&op);
            if !ours && !self.stopping {
                self.lose(DiscoveryError::System { code: status });
            }
            return;
        }
        if status != 0 {
            return self.report(DiscoveryError::System { code: status });
        }
        if self.stopping {
            return;
        }

        for record in &records {
            let Data::Ptr(target) = &record.data else { continue };
            if !same_name(&record.name, &format!("{SERVICE}.{DOMAIN}")) {
                continue;
            }
            let Some(key) = instance_key(target) else { continue };
            if record.ttl == 0 {
                self.forget(&key);
            } else if !self.instances.contains_key(&key) {
                self.instances.insert(key.clone(), Instance::default());
                self.devices.add(key.clone());
                self.resolve_new(key);
            }
        }
        for record in &records {
            let Some(key) = instance_key(&record.name) else { continue };
            if record.ttl == 0 || !self.instances.contains_key(&key) {
                continue;
            }
            match &record.data {
                Data::Srv { host, port } => self.served(&key, host, *port),
                Data::Txt(strings) => self.described(&key, strings),
                Data::Ptr(_) | Data::Address(_) => {}
            }
        }
        for record in &records {
            let Data::Address(ip) = record.data else { continue };
            // The scope a link-local address needs is the interface it was seen on, which a
            // browse result does not say. A resolve brings one with its interface.
            if is_link_local(&ip) {
                continue;
            }
            for (key, instance) in &self.instances {
                if instance.host.as_deref().is_some_and(|host| same_name(host, &record.name)) {
                    self.devices.address(key, ip, 0, record.ttl > 0);
                }
            }
        }
    }

    /// A resolve asks the device itself, where the browse result can come from the cache, and
    /// finds the interface that its link-local address needs. The device is reported once it
    /// answers, so that its first sighting is current and complete.
    fn resolve_new(&mut self, key: InstanceKey) {
        // Windows would ask for the labels on either side of the dot, which nobody answers.
        if key.name.contains('.') {
            return;
        }
        match self.resolve(&key) {
            Ok(op) => {
                if let Some(instance) = self.instances.get_mut(&key) {
                    instance.resolve = Some(op);
                }
            }
            Err(error) => self.report(error),
        }
    }

    fn served(&mut self, key: &InstanceKey, host: &str, port: u16) {
        let Some(instance) = self.instances.get_mut(key) else { return };
        if !instance.host.as_deref().is_some_and(|known| same_name(known, host)) {
            if instance.host.is_some() {
                self.devices.clear_addresses(key);
            }
            instance.host = Some(host.to_owned());
        }
        instance.port = Some(port);
        self.update(key);
    }

    fn described(&mut self, key: &InstanceKey, strings: &[String]) {
        let Some(instance) = self.instances.get_mut(key) else { return };
        instance.txt = Some(txt::read(strings.iter().map(String::as_bytes)));
        self.update(key);
    }

    fn update(&mut self, key: &InstanceKey) {
        let Some(instance) = self.instances.get(key).filter(|i| i.resolve.is_none()) else {
            return;
        };
        if let (Some(port), Some(txt)) = (instance.port, instance.txt) {
            self.devices.resolved(key, port, txt);
        }
    }

    fn forget(&mut self, key: &InstanceKey) {
        if let Some(instance) = self.instances.remove(key) {
            if let Some(op) = instance.resolve {
                self.cancel(op);
            }
            self.devices.remove(key);
        }
    }

    fn resolved(&mut self, op: u64, status: u32, service: Option<Service>) {
        // Each resolve calls back once.
        let Some(Pending { kind: Kind::Resolve { key, .. }, .. }) = self.pending.remove(&op) else {
            return;
        };
        let Some(instance) = self.instances.get_mut(&key).filter(|i| i.resolve == Some(op)) else {
            return;
        };
        instance.resolve = None;
        if self.stopping || status == ERROR_CANCELLED {
            return;
        }
        if status != 0 {
            // What the browse found still stands.
            self.report(refused(status));
        }
        if let Some(service) = service {
            match &service.host {
                Some(host) => self.served(&key, host, service.port),
                None => {
                    if let Some(instance) = self.instances.get_mut(&key) {
                        instance.port = Some(service.port);
                    }
                }
            }
            if !service.txt.is_empty() {
                self.described(&key, &service.txt);
            }
            if let Some(v4) = service.v4 {
                self.devices.address(&key, v4.into(), 0, true);
            }
            if let Some(v6) = service.v6 {
                let ip = IpAddr::from(v6);
                let scope = if is_link_local(&ip) { service.interface } else { 0 };
                self.devices.address(&key, ip, scope, true);
            }
        }
        self.update(&key);
    }

    /// The system ended the browse by itself. What it found is void, so every device goes down,
    /// and a new browse starts.
    fn lose(&mut self, error: DiscoveryError) {
        self.report(error);
        for instance in mem::take(&mut self.instances).into_values() {
            if let Some(op) = instance.resolve {
                self.cancel(op);
            }
        }
        self.devices.clear();
        if let Err(error) = self.browse() {
            self.report(error);
        }
    }
}

fn host_name() -> Result<String, DiscoveryError> {
    let mut size = 0u32;
    // SAFETY: a null buffer of size 0 asks for the size, including the NUL.
    unsafe { GetComputerNameExW(ComputerNameDnsHostname, ptr::null_mut(), &mut size) };
    let mut buffer = vec![0u16; size as usize];
    // SAFETY: `buffer` holds `size` units; on success `size` is the length without the NUL.
    if unsafe { GetComputerNameExW(ComputerNameDnsHostname, buffer.as_mut_ptr(), &mut size) } == 0 {
        // SAFETY: no other call in between.
        return Err(refused(unsafe { GetLastError() }));
    }
    String::from_utf16(&buffer[..size as usize]).map_err(|_| refused(ERROR_INVALID_DATA))
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim_end_matches('.').eq_ignore_ascii_case(b.trim_end_matches('.'))
}

/// The instance named by a full name such as `Kitchen Mac._selfecho._tcp.local`.
fn instance_key(full: &str) -> Option<InstanceKey> {
    let suffix = format!(".{SERVICE}.{DOMAIN}");
    let full = full.trim_end_matches('.');
    let at = full.len().checked_sub(suffix.len()).filter(|&at| at > 0)?;
    if !full.is_char_boundary(at) || !full[at..].eq_ignore_ascii_case(&suffix) {
        return None;
    }
    Some(InstanceKey { name: full[..at].to_owned(), domain: DOMAIN.to_owned(), interface: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_names_are_read_from_full_names() {
        let cases: [(&str, Option<&str>); 7] = [
            ("Kitchen Mac._selfecho._tcp.local", Some("Kitchen Mac")),
            ("Kitchen Mac._selfecho._tcp.local.", Some("Kitchen Mac")),
            ("猫 PC._SELFECHO._TCP.LOCAL", Some("猫 PC")),
            ("v1.2._selfecho._tcp.local", Some("v1.2")),
            ("._selfecho._tcp.local", None),
            ("Printer._ipp._tcp.local", None),
            ("_selfecho._tcp.local", None),
        ];
        for (full, expected) in cases {
            assert_eq!(
                instance_key(full).map(|key| key.name),
                expected.map(str::to_owned),
                "{full}"
            );
        }
    }
}
