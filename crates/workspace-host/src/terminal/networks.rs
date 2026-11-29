//! The networks terminals work from.
use anyhow::{Context, Result, ensure};
use std::net::Ipv4Addr;

/// An IPv4 network in CIDR form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Network {
    address: Ipv4Addr,
    prefix: u32,
}

/// What a network must be within: private, Tailscale's and carriers', link-local, and this
/// machine. Every other address may be public. This machine's is for a VPN that ends in a program
/// here, as Tailscale's userspace networking does: its callers arrive from 127.0.0.1.
const NOT_PUBLIC: [Network; 6] = [
    Network::new([10, 0, 0, 0], 8),
    Network::new([172, 16, 0, 0], 12),
    Network::new([192, 168, 0, 0], 16),
    Network::new([100, 64, 0, 0], 10),
    Network::new([169, 254, 0, 0], 16),
    Network::new([127, 0, 0, 0], 8),
];

impl Network {
    const fn new(address: [u8; 4], prefix: u32) -> Self {
        let [a, b, c, d] = address;
        Self {
            address: Ipv4Addr::new(a, b, c, d),
            prefix,
        }
    }
    /// Reads `address/prefix`, or one address, refusing a network the host must not allow.
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let malformed = || format!("“{text}” is not a network, such as 192.168.2.0/24");
        let (address, prefix) = text.split_once('/').unwrap_or((text, "32"));
        let network = Self {
            address: address.parse().with_context(malformed)?,
            prefix: prefix.parse().with_context(malformed)?,
        };
        ensure!(network.prefix <= 32, malformed());
        let first = Ipv4Addr::from(u32::from(network.address) & network.mask());
        ensure!(
            first == network.address,
            "A network starts at its first address: {first}/{}",
            network.prefix
        );
        ensure!(
            (NOT_PUBLIC.iter())
                .any(|whole| { whole.prefix <= network.prefix && whole.holds(network.address) }),
            "{network} holds public addresses"
        );
        Ok(network)
    }
    fn mask(self) -> u32 {
        u32::MAX.checked_shl(32 - self.prefix).unwrap_or(0)
    }
    pub(crate) fn holds(self, address: Ipv4Addr) -> bool {
        u32::from(address) & self.mask() == u32::from(self.address)
    }
}
impl std::fmt::Display for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_holds_its_own_addresses_and_one_address_is_a_network() {
        let network = Network::parse("192.168.2.0/24").unwrap();
        assert!(network.holds(Ipv4Addr::new(192, 168, 2, 255)));
        assert!(!network.holds(Ipv4Addr::new(192, 168, 3, 0)));
        let one = Network::parse("100.101.7.9").unwrap();
        assert_eq!(one.to_string(), "100.101.7.9/32");
        assert!(one.holds(Ipv4Addr::new(100, 101, 7, 9)));
        assert!(!one.holds(Ipv4Addr::new(100, 101, 7, 8)));
    }

    #[test]
    fn a_network_with_public_addresses_is_refused() {
        for allowed in ["10.0.0.0/8", "172.16.0.0/12", "100.64.0.0/10"] {
            assert!(Network::parse(allowed).is_ok(), "{allowed}");
        }
        for refused in [
            "0.0.0.0/0",
            "0.0.0.0/1",
            "128.0.0.0/1",
            "10.0.0.0/7",
            "172.0.0.0/8",
            "100.0.0.0/8",
            "8.8.8.8",
            "192.168.2.7/24",
            "192.168.2.0/33",
            "192.168.2.0/-1",
            "192.168.2/24",
            "::/0",
            "",
        ] {
            assert!(Network::parse(refused).is_err(), "{refused}");
        }
    }
}
