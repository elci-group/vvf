//! Optional authenticated QUIC/TLS worker and client with explicit pairing.
pub mod discovery;
pub mod enrollment;
pub mod identity;
pub mod session;
pub mod transport;
pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub fn read_peers(state: &std::path::Path) -> Result<Vec<Vec<u8>>, Error> {
    let directory = state.join("peers");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut certificates = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        if entry.path().extension().and_then(|s| s.to_str()) != Some("der") {
            continue;
        }
        if certificates.len() >= 64 || entry.metadata()?.len() > 8192 {
            return Err("peer store limits exceeded".into());
        }
        certificates.push(std::fs::read(entry.path())?);
    }
    Ok(certificates)
}
