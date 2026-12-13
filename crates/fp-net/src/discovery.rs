//! LAN discovery over mDNS/DNS-SD (`_fileporter._tcp.local.`).
//!
//! Each computer advertises its device ID, name, OS and protocol version.
//! An advertisement is only a claim: the device ID is verified against the
//! certificate when we connect.
//!
//! Addresses: virtual adapters (Hyper-V, WSL, VirtualBox, VMware, Docker,
//! VPN tunnels) are left out of the advertisement when a real network is
//! there, and the advertised `a` property lists this computer's addresses
//! best first (default route first). The other side orders what it resolves
//! (its own subnets first, then that list) and tries them in turn.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use fp_core::dto::Os;
use fp_core::{AppError, ErrorCode};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

pub const SERVICE_TYPE: &str = "_fileporter._tcp.local.";

#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    Up {
        device_id: String,
        name: String,
        os: Os,
        /// Best first; never empty.
        addrs: Vec<SocketAddr>,
    },
    Down {
        device_id: String,
    },
}

pub struct Discovery {
    daemon: ServiceDaemon,
    ad: Advert,
    closed: bool,
}

/// What this device advertises, kept so it can be re-registered after a
/// rename or hidden and shown again.
struct Advert {
    device_id: String,
    host: String,
    name: String,
    os: Os,
    port: u16,
    visible: bool,
}

impl Advert {
    fn info(&self) -> Result<ServiceInfo, AppError> {
        let v = fp_core::PROTOCOL_VERSION.to_string();
        let addrs = crate::sys::good_ipv4()
            .iter()
            .take(4)
            .map(|i| i.ip.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let props = [
            ("id", self.device_id.as_str()),
            ("name", self.name.as_str()),
            ("os", os_tag(self.os)),
            ("v", v.as_str()),
            ("a", addrs.as_str()),
        ];
        Ok(ServiceInfo::new(
            SERVICE_TYPE,
            &self.device_id,
            &self.host,
            "",
            self.port,
            &props[..],
        )
        .map_err(blocked)?
        .enable_addr_auto())
    }
}

fn os_tag(os: Os) -> &'static str {
    match os {
        Os::Macos => "macos",
        Os::Windows => "windows",
        Os::Linux => "linux",
    }
}

fn blocked(e: impl std::fmt::Display) -> AppError {
    tracing::warn!(error = %e, "mDNS unavailable");
    AppError::new(
        ErrorCode::DiscoveryBlocked,
        "FilePorter can't look for other computers on this network. You can still add one by its IP address.",
    )
}

/// A resolved peer's addresses, best first (see the module docs).
fn ordered_addrs(addrs: Vec<IpAddr>, hint: Option<&str>, port: u16) -> Vec<SocketAddr> {
    let hint: Vec<Ipv4Addr> = hint
        .unwrap_or("")
        .split(',')
        .filter_map(|a| a.trim().parse().ok())
        .collect();
    crate::sys::rank_peer_addrs(addrs, &crate::sys::good_ipv4(), &hint)
        .into_iter()
        .map(|ip| SocketAddr::new(IpAddr::V4(ip), port))
        .collect()
}

impl Discovery {
    /// Advertise this device and browse for others. `on` is called from the
    /// mDNS thread for every other FilePorter seen or lost.
    pub fn start(
        device_id: &str,
        name: &str,
        os: Os,
        port: u16,
        visible: bool,
        on: impl Fn(Found) + Send + 'static,
    ) -> Result<Self, AppError> {
        let daemon = ServiceDaemon::new().map_err(blocked)?;
        // Keep virtual adapters out, so others don't store an address they
        // can't reach (only when a real network is there).
        for name in crate::sys::virtual_interface_names() {
            tracing::debug!(interface = %name, "not advertising on a virtual adapter");
            if let Err(e) = daemon.disable_interface(mdns_sd::IfKind::Name(name)) {
                tracing::debug!(error = %e, "interface not excluded");
            }
        }
        let ad = Advert {
            device_id: device_id.to_string(),
            host: format!("fp-{}.local.", &device_id[..12.min(device_id.len())]),
            name: name.to_string(),
            os,
            port,
            visible,
        };
        if visible {
            daemon.register(ad.info()?).map_err(blocked)?;
        }
        let events = daemon.browse(SERVICE_TYPE).map_err(blocked)?;

        let me = device_id.to_string();
        std::thread::Builder::new()
            .name("fp-discovery".into())
            .spawn(move || {
                while let Ok(ev) = events.recv() {
                    match ev {
                        ServiceEvent::ServiceResolved(s) => {
                            let Some(id) = s.get_property_val_str("id").map(str::to_owned) else {
                                continue;
                            };
                            if id == me {
                                continue;
                            }
                            let addrs = ordered_addrs(
                                s.addresses.iter().map(|a| a.to_ip_addr()).collect(),
                                s.get_property_val_str("a"),
                                s.port,
                            );
                            if addrs.is_empty() {
                                continue;
                            }
                            let os = match s.get_property_val_str("os") {
                                Some("windows") => Os::Windows,
                                Some("linux") => Os::Linux,
                                _ => Os::Macos,
                            };
                            let name = s
                                .get_property_val_str("name")
                                .unwrap_or("Unknown computer")
                                .to_string();
                            on(Found::Up {
                                device_id: id,
                                name,
                                os,
                                addrs,
                            });
                        }
                        ServiceEvent::ServiceRemoved(_, fullname) => {
                            // Instance name is the device ID.
                            let id = fullname.split('.').next().unwrap_or_default().to_string();
                            if !id.is_empty() && id != me {
                                on(Found::Down { device_id: id });
                            }
                        }
                        _ => {}
                    }
                }
            })
            .map_err(blocked)?;
        Ok(Self {
            daemon,
            ad,
            closed: false,
        })
    }

    fn fullname(&self) -> String {
        format!("{}.{}", self.ad.device_id, SERVICE_TYPE)
    }

    /// Stop or start advertising this device. Browsing for others goes on.
    pub fn set_visible(&mut self, visible: bool) -> Result<(), AppError> {
        if visible == self.ad.visible {
            return Ok(());
        }
        self.ad.visible = visible;
        if visible {
            self.daemon.register(self.ad.info()?).map_err(blocked)?;
        } else {
            let _ = self.daemon.unregister(&self.fullname()).map_err(blocked)?;
        }
        Ok(())
    }

    /// Ask the network again where a device is (after a dropped transfer,
    /// in case it came back on a new address). Answers arrive as usual.
    pub fn refresh(&self, device_id: &str) {
        let name = format!("{device_id}.{SERVICE_TYPE}");
        if let Err(e) = self.daemon.verify(name, std::time::Duration::from_secs(3)) {
            tracing::debug!(error = %e, "mDNS refresh not sent");
        }
    }

    /// Advertise a new name (re-registers, so others see it at once).
    pub fn set_name(&mut self, name: &str) -> Result<(), AppError> {
        self.ad.name = name.to_string();
        if self.ad.visible {
            self.daemon.register(self.ad.info()?).map_err(blocked)?;
        }
        Ok(())
    }
}

impl Discovery {
    /// Stop, saying goodbye on the network (others drop this computer from
    /// their lists at once), waiting at most `within` for that to go out.
    pub fn close(&mut self, within: Duration) {
        if self.closed {
            return;
        }
        self.closed = true;
        match self.daemon.shutdown() {
            Ok(done) => {
                let _ = done.recv_timeout(within);
            }
            Err(e) => tracing::debug!(error = %e, "mDNS already stopped"),
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.daemon.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    #[test]
    fn resolved_addresses_are_ordered_and_ipv4_only() {
        let addrs = vec![
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(172, 24, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 24)),
        ];
        let got = ordered_addrs(addrs.clone(), None, 47800);
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got.iter().all(|a| a.port() == 47800 && a.is_ipv4()));
        assert_eq!(
            got.last().unwrap().ip(),
            IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1))
        );
        assert!(ordered_addrs(vec![IpAddr::V6(Ipv6Addr::LOCALHOST)], None, 1).is_empty());
        // The advertised preference decides between two foreign subnets.
        let got = ordered_addrs(
            vec![
                IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)),
                IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)),
            ],
            Some("198.51.100.7, 203.0.113.9"),
            1,
        );
        assert_eq!(got[0].ip(), IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)));
    }
}
