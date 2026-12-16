//! Folds what the system reports per service instance into one sighting per device.
//!
//! One device can show up as several instances: once per interface it is reachable on, and for a
//! while under an old name after it was renamed or restarted.

use crate::txt::Txt;
use crate::{Found, Sighting};
use selfecho_model::{entry::Platform, id::DeviceId};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr, SocketAddrV6};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct InstanceKey {
    pub name: String,
    pub domain: String,
    pub interface: u32,
}

#[derive(Debug, Default)]
struct Instance {
    txt: Option<Txt>,
    /// Zero until resolved.
    port: u16,
    /// Each address with the interface it was seen on, which is the scope a link-local one needs.
    addresses: BTreeSet<(IpAddr, u32)>,
    /// When its TXT record or port last changed; the newest instance names the device.
    fresh: u64,
}

#[derive(Default)]
struct Gathered {
    fresh: u64,
    name: Option<String>,
    platform: Option<Platform>,
    accepting: bool,
    candidates: Vec<(SocketAddr, u64)>,
}

pub(crate) struct Devices {
    me: DeviceId,
    instances: HashMap<InstanceKey, Instance>,
    reported: BTreeMap<DeviceId, Found>,
    clock: u64,
}

impl Devices {
    pub fn new(me: DeviceId) -> Self {
        Self { me, instances: HashMap::new(), reported: BTreeMap::new(), clock: 0 }
    }

    pub fn set_me(&mut self, me: DeviceId) {
        self.me = me;
    }

    pub fn add(&mut self, key: InstanceKey) {
        self.instances.entry(key).or_default();
    }

    pub fn remove(&mut self, key: &InstanceKey) {
        self.instances.remove(key);
    }

    pub fn clear(&mut self) {
        self.instances.clear();
    }

    /// Records a resolve result and says whether the instance is another selfEcho device, whose
    /// addresses are worth looking up.
    pub fn resolved(&mut self, key: &InstanceKey, port: u16, txt: Option<Txt>) -> bool {
        let Some(instance) = self.instances.get_mut(key) else {
            return false;
        };
        if instance.txt != txt || instance.port != port {
            self.clock += 1;
            instance.fresh = self.clock;
            instance.txt = txt;
            instance.port = port;
        }
        let peer = txt.is_some_and(|txt| txt.id != self.me);
        if !peer {
            instance.addresses.clear();
        }
        peer
    }

    pub fn address(&mut self, key: &InstanceKey, ip: IpAddr, scope: u32, added: bool) {
        let Some(instance) = self.instances.get_mut(key) else {
            return;
        };
        if added {
            instance.addresses.insert((ip, scope));
        } else {
            instance.addresses.remove(&(ip, scope));
        }
    }

    pub fn clear_addresses(&mut self, key: &InstanceKey) {
        if let Some(instance) = self.instances.get_mut(key) {
            instance.addresses.clear();
        }
    }

    /// What changed since the last call. A device with no address left is reported `Down`: there
    /// is nothing to try until an address returns.
    pub fn changes(&mut self) -> Vec<Sighting> {
        let mut current: BTreeMap<DeviceId, Gathered> = BTreeMap::new();
        for (key, instance) in &self.instances {
            let Some(txt) = instance.txt else { continue };
            if txt.id == self.me || instance.port == 0 {
                continue;
            }
            let device = current.entry(txt.id).or_default();
            if device.name.is_none() || instance.fresh >= device.fresh {
                device.fresh = instance.fresh;
                device.name = Some(key.name.clone());
                device.platform = txt.platform;
                device.accepting = txt.accepting;
            }
            for &(ip, scope) in &instance.addresses {
                device.candidates.push((socket_address(ip, instance.port, scope), instance.fresh));
            }
        }
        let mut now = BTreeMap::new();
        for (id, device) in current {
            let addresses = order(device.candidates);
            if let (Some(name), false) = (device.name, addresses.is_empty()) {
                let (platform, accepting) = (device.platform, device.accepting);
                now.insert(id, Found { id, name, platform, accepting, addresses });
            }
        }
        let mut out: Vec<Sighting> = self
            .reported
            .keys()
            .filter(|id| !now.contains_key(id))
            .map(|&id| Sighting::Down(id))
            .collect();
        out.extend(
            now.values()
                .filter(|found| self.reported.get(&found.id) != Some(found))
                .cloned()
                .map(Sighting::Up),
        );
        self.reported = now;
        out
    }
}

fn socket_address(ip: IpAddr, port: u16, scope: u32) -> SocketAddr {
    match ip {
        IpAddr::V6(v6) if is_link_local(&ip) => {
            SocketAddr::V6(SocketAddrV6::new(v6, port, 0, scope))
        }
        _ => SocketAddr::new(ip, port),
    }
}

pub(crate) fn is_link_local(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V6(v6) if v6.segments()[0] & 0xffc0 == 0xfe80)
}

/// IPv4, then routable IPv6, then link-local IPv6; within each, the freshest instance first.
/// Loopback only when nothing else is known.
fn order(mut candidates: Vec<(SocketAddr, u64)>) -> Vec<SocketAddr> {
    let rank = |addr: &SocketAddr| match addr.ip() {
        ip if ip.is_loopback() => 3,
        IpAddr::V4(_) => 0,
        ip if is_link_local(&ip) => 2,
        IpAddr::V6(_) => 1,
    };
    if candidates.iter().any(|(addr, _)| !addr.ip().is_loopback()) {
        candidates.retain(|(addr, _)| !addr.ip().is_loopback());
    }
    candidates.sort_by_key(|&(addr, fresh)| (rank(&addr), std::cmp::Reverse(fresh), addr));
    let mut seen = BTreeSet::new();
    candidates.into_iter().filter(|(addr, _)| seen.insert(*addr)).map(|(addr, _)| addr).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str, interface: u32) -> InstanceKey {
        InstanceKey { name: name.into(), domain: "local.".into(), interface }
    }

    fn peer(byte: u8, accepting: bool) -> Option<Txt> {
        Some(Txt { id: DeviceId([byte; 32]), accepting, platform: Some(Platform::Windows) })
    }

    fn up(byte: u8, name: &str, accepting: bool, addresses: &[&str]) -> Sighting {
        Sighting::Up(Found {
            id: DeviceId([byte; 32]),
            name: name.into(),
            platform: Some(Platform::Windows),
            accepting,
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
        })
    }

    #[test]
    fn addresses_are_ordered() {
        type Case = (&'static str, Vec<(&'static str, u64)>, Vec<&'static str>);
        let cases: Vec<Case> = vec![
            (
                "families",
                vec![
                    ("[fe80::1%4]:9", 1),
                    ("[2001:db8::1]:9", 1),
                    ("10.0.0.2:9", 1),
                    ("[fd00::1]:9", 1),
                ],
                vec!["10.0.0.2:9", "[2001:db8::1]:9", "[fd00::1]:9", "[fe80::1%4]:9"],
            ),
            (
                "loopback dropped",
                vec![("127.0.0.1:9", 1), ("[::1]:9", 1), ("10.0.0.2:9", 1)],
                vec!["10.0.0.2:9"],
            ),
            (
                "loopback alone kept",
                vec![("[::1]:9", 1), ("127.0.0.1:9", 1)],
                vec!["127.0.0.1:9", "[::1]:9"],
            ),
            (
                "fresher instance first",
                vec![("10.0.0.2:8", 1), ("10.0.0.3:9", 2), ("10.0.0.2:9", 2)],
                vec!["10.0.0.2:9", "10.0.0.3:9", "10.0.0.2:8"],
            ),
            ("duplicates merged", vec![("10.0.0.2:9", 1), ("10.0.0.2:9", 2)], vec!["10.0.0.2:9"]),
            (
                "same link-local, two scopes",
                vec![("[fe80::1%4]:9", 1), ("[fe80::1%7]:9", 1)],
                vec!["[fe80::1%4]:9", "[fe80::1%7]:9"],
            ),
            ("none", vec![], vec![]),
        ];
        for (label, candidates, expected) in cases {
            let candidates = candidates.into_iter().map(|(a, f)| (a.parse().unwrap(), f)).collect();
            let expected: Vec<SocketAddr> =
                expected.into_iter().map(|a| a.parse().unwrap()).collect();
            assert_eq!(order(candidates), expected, "{label}");
        }
    }

    #[test]
    fn instances_fold_into_one_sighting_per_device() {
        let me = DeviceId([0xee; 32]);
        let mut devices = Devices::new(me);
        let wifi = key("Desk", 4);
        let ethernet = key("Desk", 7);
        let v4 = "10.0.0.2".parse().unwrap();
        let v6 = "fe80::2".parse().unwrap();

        devices.add(wifi.clone());
        assert!(devices.resolved(&wifi, 9000, peer(1, false)));
        assert_eq!(devices.changes(), vec![], "no address yet");

        devices.address(&wifi, v4, 4, true);
        assert_eq!(
            devices.changes(),
            vec![up(1, "Desk", false, &["10.0.0.2:9000"])],
            "first address"
        );
        assert_eq!(devices.changes(), vec![], "nothing new");

        devices.add(ethernet.clone());
        devices.resolved(&ethernet, 9000, peer(1, false));
        devices.address(&ethernet, v4, 7, true);
        assert_eq!(devices.changes(), vec![], "same address on a second interface");
        devices.address(&ethernet, v6, 7, true);
        assert_eq!(
            devices.changes(),
            vec![up(1, "Desk", false, &["10.0.0.2:9000", "[fe80::2%7]:9000"])],
            "merged"
        );

        devices.resolved(&wifi, 9000, peer(1, true));
        assert_eq!(
            devices.changes(),
            vec![up(1, "Desk", true, &["10.0.0.2:9000", "[fe80::2%7]:9000"])],
            "opened"
        );

        devices.remove(&wifi);
        assert_eq!(
            devices.changes(),
            vec![up(1, "Desk", false, &["10.0.0.2:9000", "[fe80::2%7]:9000"])],
            "stale"
        );

        let renamed = key("Desk (2)", 4);
        devices.add(renamed.clone());
        devices.resolved(&renamed, 9001, peer(1, false));
        devices.address(&renamed, v4, 4, true);
        assert_eq!(
            devices.changes(),
            vec![up(1, "Desk (2)", false, &["10.0.0.2:9001", "10.0.0.2:9000", "[fe80::2%7]:9000"])],
            "newest name wins, its port first"
        );

        devices.remove(&ethernet);
        assert_eq!(
            devices.changes(),
            vec![up(1, "Desk (2)", false, &["10.0.0.2:9001"])],
            "old instance gone"
        );
        devices.address(&renamed, v4, 4, false);
        assert_eq!(devices.changes(), vec![Sighting::Down(DeviceId([1; 32]))], "no address left");
        devices.address(&renamed, v4, 4, true);
        assert_eq!(
            devices.changes(),
            vec![up(1, "Desk (2)", false, &["10.0.0.2:9001"])],
            "address back"
        );
        devices.remove(&renamed);
        assert_eq!(
            devices.changes(),
            vec![Sighting::Down(DeviceId([1; 32]))],
            "last instance gone"
        );
    }

    #[test]
    fn self_and_strangers_are_never_reported() {
        let me = DeviceId([0xee; 32]);
        let mut devices = Devices::new(me);
        let cases = [
            ("self", Some(Txt { id: me, accepting: true, platform: Some(Platform::Mac) })),
            ("not selfEcho", None),
        ];
        for (label, txt) in cases {
            let k = key(label, 4);
            devices.add(k.clone());
            assert!(!devices.resolved(&k, 9000, txt), "{label}");
            devices.address(&k, "10.0.0.9".parse().unwrap(), 4, true);
        }
        assert_eq!(devices.changes(), vec![]);

        let k = key("turned stranger", 4);
        devices.add(k.clone());
        devices.resolved(&k, 9000, peer(2, false));
        devices.address(&k, "10.0.0.2".parse().unwrap(), 4, true);
        assert_eq!(devices.changes().len(), 1);
        assert!(!devices.resolved(&k, 9000, None));
        assert_eq!(
            devices.changes(),
            vec![Sighting::Down(DeviceId([2; 32]))],
            "TXT became invalid"
        );

        devices.resolved(&k, 9000, peer(2, false));
        devices.address(&k, "10.0.0.2".parse().unwrap(), 4, true);
        devices.changes();
        devices.clear();
        assert_eq!(devices.changes(), vec![Sighting::Down(DeviceId([2; 32]))], "connection lost");
    }
}
