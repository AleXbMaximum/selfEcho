//! Addresses of this device, for an invitation, and addresses the user types.
//!
//! No interface is preferred for carrying the default route: finding it without a new dependency
//! means asking the system how it would reach an outside address, which names a VPN's tunnel
//! when one is up, and the other devices on the network cannot reach that.

use super::{Engine, Result};
use crate::api::SelfEchoError;
use selfecho_net::tls::DEFAULT_PORT;
use std::{
    collections::HashSet,
    io,
    net::{IpAddr, SocketAddr},
};

/// Where another device on the network can reach this one, best first.
pub fn own_ips() -> io::Result<Vec<IpAddr>> {
    let found = if_addrs::get_if_addrs()?
        .into_iter()
        .filter(|i| !i.is_loopback() && !i.is_link_local())
        .map(|i| i.ip())
        .collect();
    Ok(best_first(found))
}

/// A private IPv4 address comes first because it is what a person can type. Within a rank the
/// system's order stands: by address, the 10.x and 172.16.x that WSL, Hyper-V, Parallels and VPNs
/// often take would come before a home network's 192.168.x.
fn best_first(mut found: Vec<IpAddr>) -> Vec<IpAddr> {
    found.sort_by_key(|ip| match ip {
        IpAddr::V4(v4) if v4.is_private() => 0,
        IpAddr::V4(_) => 1,
        IpAddr::V6(_) => 2,
    });
    let mut seen = HashSet::new();
    found.retain(|ip| seen.insert(*ip));
    found
}

pub fn preferred() -> io::Result<Option<IpAddr>> {
    Ok(own_ips()?.into_iter().next())
}

pub fn own(port: u16) -> io::Result<Vec<SocketAddr>> {
    Ok(own_ips()?.into_iter().map(|ip| SocketAddr::new(ip, port)).collect())
}

impl Engine {
    /// Only on open and network changes: device lists refresh on every receipt. When the
    /// interfaces cannot be read the user is told once, until they can be read again.
    pub(super) fn read_own_ip(&self) {
        let read = preferred();
        let first_failure = {
            let mut state = self.state();
            let failed_before = state.no_interfaces;
            state.no_interfaces = read.is_err();
            state.own_ip = read.as_ref().ok().copied().flatten();
            read.is_err() && !failed_before
        };
        if let (Err(e), true) = (read, first_failure) {
            self.problem(format!(
                "The network addresses of this device could not be read: {e}. Other devices may \
                 not find it."
            ));
        }
    }
}

/// `192.168.1.5` or `192.168.1.5:47651`, and the same in IPv6.
pub fn typed(text: &str) -> Result<SocketAddr> {
    let text = text.trim();
    text.parse::<SocketAddr>()
        .or_else(|_| text.parse::<IpAddr>().map(|ip| SocketAddr::new(ip, DEFAULT_PORT)))
        .map_err(|_| {
            SelfEchoError::Invalid(format!("“{text}” is not an address like 192.168.1.5."))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_addresses_go_best_first() {
        let ips =
            |text: &[&str]| -> Vec<IpAddr> { text.iter().map(|t| t.parse().unwrap()).collect() };
        for (found, expected) in [
            (
                ips(&["fd00::2", "8.8.4.4", "192.168.1.9", "10.0.0.5", "192.168.1.9"]),
                ips(&["192.168.1.9", "10.0.0.5", "8.8.4.4", "fd00::2"]),
            ),
            (ips(&["172.16.0.2", "10.0.0.5"]), ips(&["172.16.0.2", "10.0.0.5"])),
            (vec![], vec![]),
        ] {
            assert_eq!(best_first(found.clone()), expected, "{found:?}");
        }
    }

    #[test]
    fn typed_addresses() {
        for (text, expected) in [
            ("192.168.1.5", Some("192.168.1.5:47651")),
            (" 192.168.1.5:9 ", Some("192.168.1.5:9")),
            ("fe80::1", Some("[fe80::1]:47651")),
            ("[fe80::1]:9", Some("[fe80::1]:9")),
            ("192.168.1", None),
            ("macbook.local", None),
            ("", None),
        ] {
            assert_eq!(typed(text).ok().map(|a| a.to_string()).as_deref(), expected, "{text:?}");
        }
    }
}
