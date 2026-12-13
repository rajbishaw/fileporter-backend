//! Small platform helpers: free disk space and this computer's addresses.

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

/// Bytes free for this user on the volume holding `path` (or its nearest
/// existing parent). `None` if it can't be told.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    free_space_at(p)
}

#[cfg(unix)]
fn free_space_at(p: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs is plain data; zeroed is a valid starting value.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is NUL-terminated and `st` is writable.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)] // field widths differ by platform
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

#[cfg(windows)]
fn free_space_at(p: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total, mut all_free) = (0u64, 0u64, 0u64);
    // SAFETY: `wide` is NUL-terminated; the out pointers are valid.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut all_free) };
    (ok != 0).then_some(free)
}

#[cfg(not(any(unix, windows)))]
fn free_space_at(_: &Path) -> Option<u64> {
    None
}

/// An IPv4 interface of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalIf {
    pub name: String,
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
}

impl LocalIf {
    /// `ip` is on this interface's subnet.
    pub fn same_subnet(&self, ip: Ipv4Addr) -> bool {
        let m = u32::from(self.netmask);
        m != 0 && (u32::from(self.ip) & m) == (u32::from(ip) & m)
    }
}

/// The local address the default route uses: what another computer on the
/// main network sees. Asking the OS to route a UDP socket "towards" a
/// documentation address sends no packet.
pub fn default_route_ip() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() && !v4.is_loopback() => Some(v4),
        _ => None,
    }
}

/// Adapters of virtual machines, containers and VPNs, by name: Hyper-V and
/// WSL ("vEthernet (WSL)"), VirtualBox, VMware, Docker, tunnels.
pub fn is_virtual_adapter(name: &str) -> bool {
    let n = name.to_lowercase();
    const ANYWHERE: [&str; 9] = [
        "vethernet",
        "wsl",
        "hyper-v",
        "virtualbox",
        "vmware",
        "docker",
        "vpn",
        "tailscale",
        "zerotier",
    ];
    const PREFIX: [&str; 11] = [
        "utun", "tun", "tap", "veth", "vmnet", "vboxnet", "br-", "virbr", "awdl", "llw", "ipsec",
    ];
    ANYWHERE.iter().any(|w| n.contains(w)) || PREFIX.iter().any(|p| n.starts_with(p))
}

/// How likely an address is the home or office network: 192.168/16, then
/// 10/8, then 172.16/12 (also used by Docker, WSL and Hyper-V), then
/// anything else.
pub fn lan_rank(ip: Ipv4Addr) -> u8 {
    let o = ip.octets();
    match o {
        [192, 168, ..] => 0,
        [10, ..] => 1,
        [172, b, ..] if (16..32).contains(&b) => 2,
        _ if ip.is_link_local() => 9,
        _ => 3,
    }
}

/// Usable interfaces, best first: the default route's, then by
/// [`lan_rank`]. Loopback and link-local addresses are left out, and so are
/// virtual adapters unless nothing else is left.
pub fn rank_local(ifs: Vec<LocalIf>, default: Option<Ipv4Addr>) -> Vec<LocalIf> {
    let usable: Vec<LocalIf> = ifs
        .into_iter()
        .filter(|i| !i.ip.is_loopback() && !i.ip.is_unspecified() && !i.ip.is_link_local())
        .collect();
    let physical: Vec<LocalIf> = usable
        .iter()
        .filter(|i| !is_virtual_adapter(&i.name) || Some(i.ip) == default)
        .cloned()
        .collect();
    let mut out = if physical.is_empty() {
        usable
    } else {
        physical
    };
    out.sort_by_key(|i| (Some(i.ip) != default, lan_rank(i.ip), i.name.clone()));
    out.dedup_by_key(|i| i.ip);
    out
}

/// This computer's IPv4 interfaces as the OS reports them.
fn ipv4_interfaces() -> Vec<LocalIf> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some(LocalIf {
                name: i.name.clone(),
                ip: v4.ip,
                netmask: v4.netmask,
            }),
            _ => None,
        })
        .collect()
}

/// This computer's usable IPv4 interfaces, best first (see [`rank_local`]).
pub fn good_ipv4() -> Vec<LocalIf> {
    rank_local(ipv4_interfaces(), default_route_ip())
}

/// Names of virtual adapters to keep out of discovery, unless that would
/// leave nothing.
pub fn virtual_interface_names() -> Vec<String> {
    let all = ipv4_interfaces();
    let real = all
        .iter()
        .any(|i| !i.ip.is_loopback() && !i.ip.is_link_local() && !is_virtual_adapter(&i.name));
    if !real {
        return Vec::new();
    }
    let default = default_route_ip();
    let mut names: Vec<String> = all
        .into_iter()
        .filter(|i| is_virtual_adapter(&i.name) && Some(i.ip) != default)
        .map(|i| i.name)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Order a peer's advertised addresses, best first, for connecting: on one
/// of this computer's subnets first, then in the order the peer prefers
/// (`hint`), then by [`lan_rank`]. IPv6, loopback and unspecified
/// addresses are dropped (sharing listens on IPv4).
pub fn rank_peer_addrs(addrs: Vec<IpAddr>, locals: &[LocalIf], hint: &[Ipv4Addr]) -> Vec<Ipv4Addr> {
    let mut v4: Vec<Ipv4Addr> = addrs
        .into_iter()
        .filter_map(|a| match a {
            IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() => Some(v4),
            _ => None,
        })
        .collect();
    v4.sort_by_key(|ip| {
        let local = locals.iter().any(|l| l.same_subnet(*ip));
        let pref = hint.iter().position(|h| h == ip).unwrap_or(usize::MAX);
        (
            !local,
            ip.is_link_local(),
            pref,
            lan_rank(*ip),
            u32::from(*ip),
        )
    });
    v4.dedup();
    v4
}

/// This computer's IP addresses for "Add by IP" on another computer, best
/// first: the usable IPv4 addresses (default route first, virtual adapters
/// left out), then global IPv6. Loopback and link-local addresses are left
/// out.
pub fn local_addresses() -> Vec<String> {
    let mut out: Vec<String> = good_ipv4().into_iter().map(|i| i.ip.to_string()).collect();
    let v6 = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && !is_virtual_adapter(&i.name))
        .filter_map(|i| match i.ip() {
            IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) != 0xfe80 && !v6.is_unspecified() => {
                Some(v6.to_string())
            }
            _ => None,
        });
    for a in v6 {
        if !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// "4.2 GB" style sizes for messages.
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} bytes")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_of_a_temp_folder_and_missing_children() {
        let dir = tempfile::tempdir().unwrap();
        let free = free_space(dir.path()).expect("free space");
        assert!(free > 0);
        // A folder that doesn't exist yet uses its nearest parent.
        assert!(free_space(&dir.path().join("a/b/c")).is_some());
    }

    #[test]
    fn addresses_skip_loopback() {
        for a in local_addresses() {
            let ip: IpAddr = a.parse().unwrap();
            assert!(!ip.is_loopback(), "{a}");
        }
    }

    fn lif(name: &str, ip: [u8; 4], mask: [u8; 4]) -> LocalIf {
        LocalIf {
            name: name.into(),
            ip: Ipv4Addr::from(ip),
            netmask: Ipv4Addr::from(mask),
        }
    }

    /// A Windows PC with Hyper-V, WSL and a VPN: the LAN address wins.
    #[test]
    fn local_ranking_prefers_the_default_route_and_skips_virtual_adapters() {
        let ifs = vec![
            lif("vEthernet (WSL)", [172, 24, 0, 1], [255, 255, 240, 0]),
            lif(
                "vEthernet (Default Switch)",
                [172, 30, 16, 1],
                [255, 255, 240, 0],
            ),
            lif(
                "VirtualBox Host-Only Network",
                [192, 168, 56, 1],
                [255, 255, 255, 0],
            ),
            lif("Ethernet 2", [10, 8, 0, 6], [255, 255, 255, 0]),
            lif("Wi-Fi", [192, 168, 1, 24], [255, 255, 255, 0]),
            lif(
                "Loopback Pseudo-Interface 1",
                [127, 0, 0, 1],
                [255, 0, 0, 0],
            ),
            lif("Ethernet 3", [169, 254, 3, 4], [255, 255, 0, 0]),
        ];
        let got = rank_local(ifs.clone(), Some(Ipv4Addr::new(10, 8, 0, 6)));
        let ips: Vec<String> = got.iter().map(|i| i.ip.to_string()).collect();
        assert_eq!(ips, ["10.8.0.6", "192.168.1.24"], "default route first");
        let got = rank_local(ifs.clone(), None);
        assert_eq!(got[0].ip, Ipv4Addr::new(192, 168, 1, 24));
        // Only virtual adapters: better than nothing.
        let only = vec![lif("vEthernet (WSL)", [172, 24, 0, 1], [255, 255, 240, 0])];
        assert_eq!(rank_local(only, None).len(), 1);
        for v in [
            "utun3",
            "docker0",
            "vmnet8",
            "VMware Network Adapter VMnet1",
            "tap0",
            "br-1a2b",
        ] {
            assert!(is_virtual_adapter(v), "{v}");
        }
        for p in ["en0", "Wi-Fi", "Ethernet", "eth0", "wlan0", "WLAN"] {
            assert!(!is_virtual_adapter(p), "{p}");
        }
    }

    #[test]
    fn peer_addresses_on_our_subnet_come_first() {
        let locals = [lif("Wi-Fi", [192, 168, 1, 24], [255, 255, 255, 0])];
        let ip = |a: [u8; 4]| IpAddr::V4(Ipv4Addr::from(a));
        let addrs = vec![
            ip([172, 24, 0, 1]),
            IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
            ip([169, 254, 1, 1]),
            ip([192, 168, 1, 50]),
            ip([10, 0, 0, 5]),
            ip([127, 0, 0, 1]),
        ];
        let got = rank_peer_addrs(addrs.clone(), &locals, &[]);
        let s: Vec<String> = got.iter().map(|i| i.to_string()).collect();
        assert_eq!(s, ["192.168.1.50", "10.0.0.5", "172.24.0.1", "169.254.1.1"]);
        // The peer's own preference breaks ties between non-local addresses.
        let got = rank_peer_addrs(addrs, &[], &[Ipv4Addr::new(172, 24, 0, 1)]);
        assert_eq!(got[0], Ipv4Addr::new(172, 24, 0, 1));
        assert!(rank_peer_addrs(vec![], &locals, &[]).is_empty());
    }

    #[test]
    fn default_route_needs_no_network_traffic() {
        // Either an address (with a route) or None (offline); never loopback.
        if let Some(ip) = default_route_ip() {
            assert!(!ip.is_loopback() && !ip.is_unspecified());
        }
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_bytes(12), "12 bytes");
        assert_eq!(human_bytes(4_200_000_000), "4.2 GB");
    }
}
