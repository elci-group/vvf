//! LAN discovery for authenticated VVF workers.
//!
//! Discovery only locates a TLS/TCP endpoint. TXT records are unauthenticated
//! hints and must never be treated as a trust decision.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::net::IpAddr;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use sha2::{Digest, Sha256};

const SERVICE_TYPE: &str = "_vvf-dx._tcp.local.";
const QUIC_SERVICE_TYPE: &str = "_vvf-dx._udp.local.";
const MAX_RECORDS: usize = 256;
const MAX_EVENTS: usize = MAX_RECORDS * 8;
const MAX_NODE_ID_LEN: usize = 256;

type DiscoveryError = Box<dyn Error + Send + Sync>;

/// A discovered worker endpoint on the local network.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Peer {
    pub node_id: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    pub transport: String,
}

/// Owns an mDNS advertisement for the lifetime of the value.
///
/// Dropping this value unregisters the service and shuts down its daemon.
pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// Advertise this worker as a TLS-over-TCP fallback endpoint.
///
/// The service intentionally advertises only minimal protocol metadata. It
/// does not publish hardware details, and the advertised node ID is not proof
/// of identity; callers must authenticate the TLS peer independently.
pub fn advertise(node_id: &str, port: u16) -> Result<Advertisement, DiscoveryError> {
    advertise_transport(node_id, port, SERVICE_TYPE, "tls-tcp")
}

/// Advertise an authenticated QUIC endpoint using the native UDP service type.
pub fn advertise_quic(node_id: &str, port: u16) -> Result<Advertisement, DiscoveryError> {
    advertise_transport(node_id, port, QUIC_SERVICE_TYPE, "quic")
}

fn advertise_transport(
    node_id: &str,
    port: u16,
    service_type: &str,
    transport: &str,
) -> Result<Advertisement, DiscoveryError> {
    if node_id.is_empty() || node_id.len() > MAX_NODE_ID_LEN || port == 0 {
        return Err("node ID must be 1..=256 bytes and port must be nonzero".into());
    }

    let instance = format!("vvf-{}", hex_digest(node_id.as_bytes()));
    let host = format!("{instance}.local.");
    let properties = [
        ("transport", transport),
        ("version", "1"),
        ("role", "worker"),
        ("auth", "required"),
        ("node_id", node_id),
    ];
    let service = ServiceInfo::new(
        service_type,
        &instance,
        &host,
        "0.0.0.0",
        port,
        &properties[..],
    )?
    .enable_addr_auto();

    let daemon = ServiceDaemon::new()?;
    let fullname = service.get_fullname().to_owned();
    if let Err(error) = daemon.register(service) {
        let _ = daemon.shutdown();
        return Err(Box::new(error));
    }

    Ok(Advertisement { daemon, fullname })
}

/// Discover compatible worker advertisements for up to `timeout`.
///
/// Results are deduplicated by node ID and sorted by ID. Only records with the
/// expected transport, protocol version, worker role, and required auth flag
/// are returned. At most 256 resolved service records are processed.
pub fn discover(timeout: Duration) -> Result<Vec<Peer>, DiscoveryError> {
    let daemon = ServiceDaemon::new()?;
    let tcp = daemon.browse(SERVICE_TYPE)?;
    let quic = match daemon.browse(QUIC_SERVICE_TYPE) {
        Ok(receiver) => receiver,
        Err(error) => {
            let _ = daemon.shutdown();
            return Err(error.into());
        }
    };
    let deadline = std::time::Instant::now()
        .checked_add(timeout)
        .ok_or("discovery timeout overflow")?;
    let mut peers: BTreeMap<(String, String, u16), BTreeSet<IpAddr>> = BTreeMap::new();
    let mut events = 0;
    let mut resolved = 0;
    while std::time::Instant::now() < deadline && events < MAX_EVENTS && resolved < MAX_RECORDS {
        let mut progress = false;
        for (receiver, expected) in [(&tcp, "tls-tcp"), (&quic, "quic")] {
            while let Ok(event) = receiver.try_recv() {
                progress = true;
                events += 1;
                if let ServiceEvent::ServiceResolved(info) = event {
                    resolved += 1;
                    if info.get_property_val_str("transport") == Some(expected) {
                        if let Some(id) = resolved_node_id(&info) {
                            peers
                                .entry((id, expected.to_owned(), info.get_port()))
                                .or_default()
                                .extend(info.get_addresses().iter().copied());
                        }
                    }
                }
                if events >= MAX_EVENTS || resolved >= MAX_RECORDS {
                    break;
                }
            }
            if events >= MAX_EVENTS || resolved >= MAX_RECORDS {
                break;
            }
        }
        if !progress {
            std::thread::sleep(
                Duration::from_millis(20)
                    .min(deadline.saturating_duration_since(std::time::Instant::now())),
            );
        }
    }
    let _ = daemon.stop_browse(SERVICE_TYPE);
    let _ = daemon.stop_browse(QUIC_SERVICE_TYPE);
    let _ = daemon.shutdown();
    Ok(peers
        .into_iter()
        .filter_map(|((node_id, transport, port), addresses)| {
            (!addresses.is_empty() && port != 0).then_some(Peer {
                node_id,
                transport,
                port,
                addresses: addresses.into_iter().collect(),
            })
        })
        .collect())
}

fn resolved_node_id(info: &ServiceInfo) -> Option<String> {
    let transport = info.get_property_val_str("transport")?;
    let version = info.get_property_val_str("version")?;
    let role = info.get_property_val_str("role")?;
    let auth = info.get_property_val_str("auth")?;
    let node_id = info.get_property_val_str("node_id")?;

    if !accept_metadata(transport, version, role, auth)
        || node_id.is_empty()
        || node_id.len() > MAX_NODE_ID_LEN
    {
        return None;
    }
    Some(node_id.to_owned())
}

fn accept_metadata(transport: &str, version: &str, role: &str, auth: &str) -> bool {
    (transport == "tls-tcp" || transport == "quic")
        && version == "1"
        && role == "worker"
        && auth == "required"
}

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::{accept_metadata, hex_digest};

    #[test]
    fn accepts_only_the_advertised_tls_tcp_worker_protocol() {
        assert!(accept_metadata("tls-tcp", "1", "worker", "required"));
        assert!(accept_metadata("quic", "1", "worker", "required"));
        assert!(!accept_metadata("tls-tcp", "2", "worker", "required"));
        assert!(!accept_metadata("tls-tcp", "1", "controller", "required"));
        assert!(!accept_metadata("tls-tcp", "1", "worker", "optional"));
    }

    #[test]
    fn instance_suffix_is_safe_and_distinguishes_opaque_ids() {
        assert_eq!(hex_digest(b"cert/hash").len(), 32);
        assert_ne!(hex_digest(b"cert/hash"), hex_digest(b"cert/hasl"));
    }
}
