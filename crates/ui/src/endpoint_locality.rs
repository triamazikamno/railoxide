//! Where an RPC endpoint's address leads, judged from the URL text alone.
use std::net::{Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointLocality {
    /// Only this computer sees the requests.
    SameComputer,
    /// Another device may answer, at an address a Tor exit can't reach.
    LocalNetwork,
    Remote,
}

/// Classifies `url` by its host, or returns none when the text isn't a URL with a host.
#[must_use]
pub fn endpoint_locality(url: &str) -> Option<EndpointLocality> {
    let url = Url::parse(url.trim()).ok()?;
    Some(match url.host()? {
        Host::Ipv4(ip) => ipv4_locality(ip),
        Host::Ipv6(ip) => ip
            .to_ipv4_mapped()
            .map_or_else(|| ipv6_locality(ip), ipv4_locality),
        Host::Domain(name) => name_locality(name),
    })
}

const fn ipv4_locality(ip: Ipv4Addr) -> EndpointLocality {
    match ip.octets() {
        [127, ..] => EndpointLocality::SameComputer,
        // Private, link-local, and the shared space that VPNs such as Tailscale use.
        [10, ..] | [172, 16..=31, ..] | [192, 168, ..] | [169, 254, ..] | [100, 64..=127, ..] => {
            EndpointLocality::LocalNetwork
        }
        _ => EndpointLocality::Remote,
    }
}

const fn ipv6_locality(ip: Ipv6Addr) -> EndpointLocality {
    if ip.is_loopback() {
        EndpointLocality::SameComputer
    } else if ip.is_unique_local() || ip.is_unicast_link_local() {
        EndpointLocality::LocalNetwork
    } else {
        EndpointLocality::Remote
    }
}

fn name_locality(name: &str) -> EndpointLocality {
    let name = name.to_ascii_lowercase();
    match name.strip_suffix('.').unwrap_or(&name).rsplit_once('.') {
        None if name == "localhost" => EndpointLocality::SameComputer,
        // The system resolver looks up `localhost.` and `*.localhost`, so they may not be this
        // computer.
        None | Some((_, "local" | "localhost")) => EndpointLocality::LocalNetwork,
        Some(_) => EndpointLocality::Remote,
    }
}

#[cfg(test)]
mod tests {
    use super::{EndpointLocality, endpoint_locality};

    #[test]
    fn classifies_hosts_by_who_can_reach_them() {
        use EndpointLocality::{LocalNetwork, Remote, SameComputer};
        for (url, expected) in [
            ("http://127.0.0.1:8545", Some(SameComputer)),
            ("http://127.255.255.254", Some(SameComputer)),
            ("http://[::1]:8545", Some(SameComputer)),
            ("http://[::ffff:127.0.0.1]", Some(SameComputer)),
            ("http://LOCALHOST:8545", Some(SameComputer)),
            ("http://LOCALHOST.:8545", Some(LocalNetwork)),
            ("http://node.localhost:8545", Some(LocalNetwork)),
            ("http://10.0.0.1", Some(LocalNetwork)),
            ("http://172.16.0.1", Some(LocalNetwork)),
            ("http://172.31.255.255", Some(LocalNetwork)),
            ("http://192.168.1.20:8545", Some(LocalNetwork)),
            ("http://169.254.1.1", Some(LocalNetwork)),
            ("http://100.64.0.1", Some(LocalNetwork)),
            ("http://100.127.255.255", Some(LocalNetwork)),
            ("http://[::ffff:192.168.1.20]", Some(LocalNetwork)),
            ("http://[fd00::1]", Some(LocalNetwork)),
            ("http://[fe80::1]", Some(LocalNetwork)),
            ("http://nas.local:8545", Some(LocalNetwork)),
            ("http://nas:8545", Some(LocalNetwork)),
            ("https://node.example.org", Some(Remote)),
            ("https://localhost.example.org", Some(Remote)),
            ("http://128.0.0.1", Some(Remote)),
            ("http://11.0.0.1", Some(Remote)),
            ("http://172.15.255.255", Some(Remote)),
            ("http://172.32.0.1", Some(Remote)),
            ("http://192.169.0.1", Some(Remote)),
            ("http://169.253.1.1", Some(Remote)),
            ("http://100.63.255.255", Some(Remote)),
            ("http://100.128.0.1", Some(Remote)),
            ("http://[::ffff:8.8.8.8]", Some(Remote)),
            ("http://[2001:db8::1]", Some(Remote)),
            ("", None),
            ("http://", None),
            ("127.0.0.1:8545", None),
            ("my node", None),
        ] {
            assert_eq!(endpoint_locality(url), expected, "{url}");
        }
    }
}
