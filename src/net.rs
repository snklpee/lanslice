//! LAN address discovery and ranking.
//!
//! The web URL embedded in the QR code has to be reachable from the other
//! device. We do not depend on a default route (there is none on an offline
//! hotspot), so every non-loopback IPv4 interface is ranked by how likely it
//! is to be the LAN-facing one. VPN, container and Apple peer-to-peer
//! interfaces are pushed down; Wi-Fi/Ethernet and hotspot bridges rise up.

use std::net::Ipv4Addr;

use if_addrs::{get_if_addrs, IfAddr, IfOperStatus};

/// A non-loopback IPv4 address with the interface it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub ip: Ipv4Addr,
    pub score: i32,
}

/// Which address to advertise, plus every other candidate for the fallback
/// list printed under the QR code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub primary: Ipv4Addr,
    pub primary_iface: Option<String>,
    pub primary_is_fallback_loopback: bool,
    pub alternates: Vec<Candidate>,
}

fn is_virtual_name(lower: &str) -> bool {
    const VIRTUAL_PREFIXES: &[&str] = &[
        "utun",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "zt",
        "zerotier",
        "awdl",
        "llw",
        "docker",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "br-",
        "podman",
        "cni",
        "flannel",
        "kube",
        "ipsec",
        "gif",
        "stf",
        "anpi",
        "ham",
        "ppp",
    ];
    VIRTUAL_PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn is_preferred_name(lower: &str) -> bool {
    const PREFERRED_PREFIXES: &[&str] = &[
        "en",
        "wl",
        "wlan",
        "wifi",
        "wi-fi",
        "eth",
        "ethernet",
        "bridge",
        "br0",
        "ap",
        "hotspot",
        "softap",
        "local area connection",
        "wi-fi direct",
    ];
    PREFERRED_PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn is_shared_cgnat(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (o[1] & 0xc0) == 64
}

/// Score a candidate interface address. Higher is more likely reachable from a
/// phone on the same Wi-Fi/hotspot.
pub fn score_interface(name: &str, ip: Ipv4Addr) -> i32 {
    let lower = name.to_ascii_lowercase();
    let mut score = 0;

    if ip.is_private() {
        score += 60;
    } else if is_shared_cgnat(ip) {
        score += 25;
    } else if ip.is_link_local() {
        // Ad-hoc / direct links can be the only path on an offline network,
        // so keep them as a fallback rather than discarding them.
        score -= 20;
    } else if !ip.is_unspecified() && !ip.is_broadcast() && !ip.is_multicast() {
        // Public address: still possibly the LAN-facing one behind a weak
        // router, but private ranges rank above it.
        score += 10;
    }

    if is_preferred_name(&lower) {
        score += 40;
    }
    if lower.starts_with("bridge") {
        // macOS Internet Sharing (Mac as Wi-Fi hotspot) uses bridge100 with a
        // 192.168.x.1 address. Prefer it slightly over the uplink interface,
        // because phones on the shared Wi-Fi reach the bridge, not the uplink.
        score += 15;
    }
    if lower.starts_with("local area connection*") {
        // Windows Mobile Hotspot uses "Local Area Connection* N" with
        // 192.168.137.1; like the macOS bridge, that is the interface phones
        // on the hotspot can reach.
        score += 15;
    }
    if is_virtual_name(&lower) {
        score -= 80;
    }
    if ip.is_link_local() {
        score -= 25;
    }
    score
}

/// Build a ranked candidate list from raw interface data. Pure function so
/// address-selection behaviour can be tested without real network interfaces.
pub fn rank_interfaces<I>(interfaces: I) -> Vec<Candidate>
where
    I: IntoIterator<Item = (String, Ipv4Addr)>,
{
    let mut out: Vec<Candidate> = interfaces
        .into_iter()
        .filter(|(_, ip)| usable_ipv4(*ip))
        .map(|(name, ip)| Candidate {
            score: score_interface(&name, ip),
            name,
            ip,
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.ip.octets().cmp(&b.ip.octets()))
    });
    // A machine can have several addresses on one interface (aliases). Keep
    // each distinct IP, but drop exact duplicates.
    out.dedup_by(|a, b| a.ip == b.ip && a.name == b.name);
    out
}

fn usable_ipv4(ip: Ipv4Addr) -> bool {
    !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast())
}

/// Select the primary advertised IPv4 address. `override_host` wins when set.
pub fn select(candidates: &[Candidate], override_host: Option<Ipv4Addr>) -> Selection {
    if let Some(ip) = override_host {
        let primary_iface = candidates
            .iter()
            .find(|c| c.ip == ip)
            .map(|c| c.name.clone());
        let alternates = candidates.iter().filter(|c| c.ip != ip).cloned().collect();
        return Selection {
            primary: ip,
            primary_iface,
            primary_is_fallback_loopback: ip.is_loopback(),
            alternates,
        };
    }

    if let Some(first) = candidates.first() {
        return Selection {
            primary: first.ip,
            primary_iface: Some(first.name.clone()),
            primary_is_fallback_loopback: false,
            alternates: candidates.iter().skip(1).cloned().collect(),
        };
    }

    Selection {
        primary: Ipv4Addr::LOCALHOST,
        primary_iface: None,
        primary_is_fallback_loopback: true,
        alternates: Vec::new(),
    }
}

/// Read IPv4 interfaces from the OS and rank them. Errors are treated as "no
/// candidates"; the caller falls back to loopback and tells the user.
pub fn system_candidates() -> Vec<Candidate> {
    let Ok(ifaces) = get_if_addrs() else {
        return Vec::new();
    };
    let usable: Vec<(String, Ipv4Addr)> = ifaces
        .into_iter()
        .filter(|iface| {
            // Down/not-present interfaces can still hold a stale address.
            !matches!(
                iface.oper_status,
                IfOperStatus::Down
                    | IfOperStatus::NotPresent
                    | IfOperStatus::LowerLayerDown
                    | IfOperStatus::Dormant
            )
        })
        .filter_map(|iface| match iface.addr {
            IfAddr::V4(v4) => Some((iface.name, v4.ip)),
            IfAddr::V6(_) => None,
        })
        .collect();
    rank_interfaces(usable)
}

/// Build the browser URL shared in the QR code.
pub fn share_url(host: Ipv4Addr, port: u16, token: &str) -> String {
    format!("http://{host}:{port}/s/{token}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, ip: &str) -> (String, Ipv4Addr) {
        (name.to_string(), ip.parse().unwrap())
    }

    #[test]
    fn wifi_beats_vpn_and_apple_peer_to_peer() {
        let ranked = rank_interfaces(vec![
            c("utun4", "10.8.0.2"),
            c("awdl0", "169.254.10.20"),
            c("en0", "192.168.1.23"),
            c("llw0", "169.254.10.21"),
        ]);
        assert_eq!(ranked.first().unwrap().name, "en0");
        assert_eq!(
            ranked.first().unwrap().ip,
            "192.168.1.23".parse::<Ipv4Addr>().unwrap()
        );
    }

    #[test]
    fn mac_internet_sharing_bridge_is_preferred_over_uplink() {
        let ranked = rank_interfaces(vec![c("en0", "10.0.0.12"), c("bridge100", "192.168.2.1")]);
        assert_eq!(ranked.first().unwrap().name, "bridge100");
        assert_eq!(
            ranked.first().unwrap().ip,
            "192.168.2.1".parse::<Ipv4Addr>().unwrap()
        );
    }

    #[test]
    fn phone_hotspot_client_uses_wifi_interface() {
        let ranked = rank_interfaces(vec![
            c("lo0", "127.0.0.1"),
            c("en0", "172.20.10.3"),
            c("utun3", "100.64.0.9"),
        ]);
        let sel = select(&ranked, None);
        assert_eq!(sel.primary, "172.20.10.3".parse::<Ipv4Addr>().unwrap());
        assert_eq!(sel.primary_iface.as_deref(), Some("en0"));
        assert!(!sel.primary_is_fallback_loopback);
        assert!(sel.alternates.iter().any(|x| x.name == "utun3"));
    }

    #[test]
    fn windows_mobile_hotspot_interface_is_reachable() {
        let ranked = rank_interfaces(vec![
            c("vEthernet (WSL)", "172.24.0.1"),
            c("Local Area Connection* 2", "192.168.137.1"),
            c("Ethernet", "10.0.0.8"),
        ]);
        let sel = select(&ranked, None);
        assert_eq!(sel.primary, "192.168.137.1".parse::<Ipv4Addr>().unwrap());
    }

    #[test]
    fn link_local_survives_as_last_resort() {
        let ranked = rank_interfaces(vec![c("en7", "169.254.12.34")]);
        let sel = select(&ranked, None);
        assert_eq!(sel.primary, "169.254.12.34".parse::<Ipv4Addr>().unwrap());
        assert!(!sel.primary_is_fallback_loopback);
    }

    #[test]
    fn no_interfaces_falls_back_to_loopback() {
        let ranked = rank_interfaces(vec![c("lo0", "127.0.0.1")]);
        let sel = select(&ranked, None);
        assert_eq!(sel.primary, Ipv4Addr::LOCALHOST);
        assert!(sel.primary_is_fallback_loopback);
        assert!(sel.alternates.is_empty());
    }

    #[test]
    fn explicit_host_override_wins() {
        let ranked = rank_interfaces(vec![c("en0", "192.168.1.23")]);
        let sel = select(&ranked, Some("10.1.2.3".parse().unwrap()));
        assert_eq!(sel.primary, "10.1.2.3".parse::<Ipv4Addr>().unwrap());
        assert!(sel.primary_iface.is_none());
        assert_eq!(sel.alternates.len(), 1);
        assert_eq!(
            sel.alternates[0].ip,
            "192.168.1.23".parse::<Ipv4Addr>().unwrap()
        );
    }

    #[test]
    fn share_url_is_token_scoped() {
        assert_eq!(
            share_url("192.168.1.23".parse().unwrap(), 40000, "abc123"),
            "http://192.168.1.23:40000/s/abc123/"
        );
    }
}
