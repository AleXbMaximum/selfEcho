//! Against the real system daemon on this machine.
#![cfg(any(target_os = "macos", target_os = "ios", windows))]

use selfecho_discovery::{Announcement, Discovery, Found, Sighting};
use selfecho_model::{entry::Platform, id::DeviceId};
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

fn random_id() -> DeviceId {
    let mut bytes = [0u8; 32];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        chunk.copy_from_slice(&RandomState::new().hash_one((i, Instant::now())).to_le_bytes());
    }
    DeviceId(bytes)
}

fn announcement(label: &str, port: u16) -> Announcement {
    let id = random_id();
    Announcement {
        name: format!("selfecho-test-{label}-{}", &id.to_string()[..8]),
        id,
        platform: Platform::Windows,
        port,
        accepting: false,
    }
}

fn start(me: Announcement) -> (Discovery, Receiver<Sighting>) {
    let (tx, rx) = mpsc::channel();
    let discovery = Discovery::start(me, move |sighting| {
        let _ = tx.send(sighting);
    })
    .expect("start discovery");
    (discovery, rx)
}

/// Sightings of other test devices are skipped; a `Failed` sighting fails the test loudly.
fn wait_for(
    rx: &Receiver<Sighting>,
    what: &str,
    mut wanted: impl FnMut(&Sighting) -> bool,
) -> Sighting {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(Sighting::Failed(error)) => panic!("while waiting for {what}: {error}"),
            Ok(sighting) if wanted(&sighting) => return sighting,
            Ok(_) => {}
            Err(_) => panic!("timed out waiting for {what}"),
        }
    }
}

fn up_of(id: DeviceId) -> impl FnMut(&Sighting) -> bool {
    move |s| matches!(s, Sighting::Up(found) if found.id == id)
}

/// The addresses a device keeps when it announces again. Windows registers anew to change what it
/// announces, and its resolve then reports the link-local address of whichever interface answers
/// first, which on a host with more than one differs from run to run.
fn lasting(addresses: &[SocketAddr]) -> Vec<SocketAddr> {
    let link_local = |addr: &SocketAddr| match addr.ip() {
        IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
        IpAddr::V4(_) => false,
    };
    addresses.iter().filter(|addr| !(cfg!(windows) && link_local(addr))).copied().collect()
}

fn found(sighting: Sighting) -> Found {
    match sighting {
        Sighting::Up(found) => found,
        other => panic!("expected Up, got {other:?}"),
    }
}

#[test]
#[ignore = "needs the local network permission of the process running the tests"]
fn two_devices_find_each_other_follow_pairing_and_see_the_drop() {
    let a_me = announcement("a", 47001);
    let b_me = announcement("b", 47002);
    let (a, a_seen) = start(a_me.clone());
    let (b, b_seen) = start(b_me.clone());

    let b_found = found(wait_for(&a_seen, "a to see b", up_of(b_me.id)));
    assert_eq!(b_found.name, b_me.name);
    assert_eq!(b_found.platform, Some(Platform::Windows));
    assert!(!b_found.accepting);
    assert!(!b_found.addresses.is_empty());
    assert!(b_found.addresses.iter().all(|addr| addr.port() == 47002), "{:?}", b_found.addresses);
    let a_found = found(wait_for(&b_seen, "b to see a", up_of(a_me.id)));
    assert_eq!(a_found.name, a_me.name);

    b.announce(Announcement { accepting: true, ..b_me.clone() }).expect("open pairing");
    let opened = found(wait_for(
        &a_seen,
        "b to open",
        |s| matches!(s, Sighting::Up(f) if f.id == b_me.id && f.accepting),
    ));
    assert_eq!(lasting(&opened.addresses), lasting(&b_found.addresses));

    b.announce(Announcement { accepting: false, ..b_me.clone() }).expect("close pairing");
    wait_for(
        &a_seen,
        "b to close",
        |s| matches!(s, Sighting::Up(f) if f.id == b_me.id && !f.accepting),
    );

    let renamed =
        Announcement { name: format!("{}-renamed", b_me.name), port: 47003, ..b_me.clone() };
    b.announce(renamed.clone()).expect("rename");
    wait_for(
        &a_seen,
        "b under its new name and port",
        |s| matches!(s, Sighting::Up(f) if f.id == b_me.id && f.name == renamed.name && f.addresses.iter().all(|a| a.port() == 47003)),
    );

    drop(b);
    wait_for(&a_seen, "b to go down", |s| *s == Sighting::Down(b_me.id));
    for sighting in a_seen.try_iter() {
        assert!(!matches!(sighting, Sighting::Up(ref f) if f.id == a_me.id), "a saw itself");
    }
    drop(a);
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn cpu_time() -> Duration {
    // struct rusage begins with ru_utime and ru_stime, each a 16-byte timeval on 64-bit Darwin.
    let mut usage = [0i64; 18];
    extern "C" {
        fn getrusage(who: i32, usage: *mut i64) -> i32;
    }
    // SAFETY: `usage` is 144 bytes, the size of struct rusage on 64-bit Darwin; RUSAGE_SELF is 0.
    assert_eq!(unsafe { getrusage(0, usage.as_mut_ptr()) }, 0);
    let timeval = |sec: i64, usec: i64| {
        Duration::from_secs(sec as u64) + Duration::from_micros((usec & 0xffff_ffff) as u64)
    };
    timeval(usage[0], usage[1]) + timeval(usage[2], usage[3])
}

#[cfg(windows)]
fn cpu_time() -> Duration {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [creation, exit, kernel, user] = &mut times;
    // SAFETY: four writable FILETIMEs and the pseudo-handle of this process.
    assert_ne!(unsafe { GetProcessTimes(GetCurrentProcess(), creation, exit, kernel, user) }, 0);
    let ticks = |t: &FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // In units of 100 ns.
    Duration::from_nanos((ticks(&times[2]) + ticks(&times[3])) * 100)
}

#[test]
#[ignore = "needs the local network permission and takes 20 seconds"]
fn idle_discovery_costs_no_cpu() {
    let a_me = announcement("idle-a", 47011);
    let b_me = announcement("idle-b", 47012);
    let (_a, a_seen) = start(a_me);
    let (_b, _b_seen) = start(b_me.clone());
    wait_for(&a_seen, "a to see b", up_of(b_me.id));
    std::thread::sleep(Duration::from_secs(2));
    let before = cpu_time();
    std::thread::sleep(Duration::from_secs(20));
    let spent = cpu_time() - before;
    eprintln!("CPU time of two idle Discovery objects over 20 s: {spent:?}");
    assert!(spent < Duration::from_millis(20), "{spent:?}");
}
