//! Addresses of this device, for an invitation, and addresses the user types.

use super::Result;
use crate::api::SelfEchoError;
use selfecho_net::tls::DEFAULT_PORT;
use std::net::{IpAddr, SocketAddr};

/// Where another device on the network can reach this one, best first. A private IPv4 address
/// comes first because it is what a person can type.
pub fn own_ips() -> Vec<IpAddr> {
    let mut found: Vec<IpAddr> = match if_addrs::get_if_addrs() {
        Ok(all) => all
            .into_iter()
            .filter(|i| !i.is_loopback() && !i.is_link_local())
            .map(|i| i.ip())
            .collect(),
        Err(e) => {
            log::warn!("this device's addresses could not be read: {e}");
            Vec::new()
        }
    };
    found.sort_by_key(|ip| match ip {
        IpAddr::V4(v4) if v4.is_private() => 0,
        IpAddr::V4(_) => 1,
        IpAddr::V6(_) => 2,
    });
    found.dedup();
    found
}

pub fn own(port: u16) -> Vec<SocketAddr> {
    own_ips().into_iter().map(|ip| SocketAddr::new(ip, port)).collect()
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
