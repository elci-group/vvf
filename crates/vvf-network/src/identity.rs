use rcgen::{Certificate, CertificateParams, DistinguishedName, DnType, SanType};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

const CERT_FILE: &str = "cert.der";
const KEY_FILE: &str = "key.der";
const ALPN: &[u8] = b"vvf-np/1-cbor";
type IdentityResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// A persistent self-signed node identity. Trust is granted only by explicitly
/// supplying a peer's certificate DER to the config builders.
#[derive(Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

impl Identity {
    /// Load `<directory>/cert.der` and `<directory>/key.der`, or create both.
    /// A partially present identity is rejected rather than silently replaced.
    pub fn load_or_create(directory: &Path) -> IdentityResult<Self> {
        fs::create_dir_all(directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
        }
        let cert_path = directory.join(CERT_FILE);
        let key_path = directory.join(KEY_FILE);
        let cert_exists = cert_path.exists();
        let key_exists = key_path.exists();
        if cert_exists != key_exists {
            return Err("partial identity: cert.der and key.der must both exist".into());
        }
        if cert_exists {
            if fs::metadata(&cert_path)?.len() > 16384 || fs::metadata(&key_path)?.len() > 16384 {
                return Err("identity file exceeds 16 KiB".into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600))?;
            }
            return Ok(Self {
                cert_der: fs::read(cert_path)?,
                key_der: fs::read(key_path)?,
            });
        }

        let mut params = CertificateParams::new(vec!["vvf.local".to_owned()]);
        params.subject_alt_names = vec![SanType::DnsName("vvf.local".into())];
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, "vvf.local");
        params.distinguished_name = dn;
        let certificate = Certificate::from_params(params)?;
        let cert_der = certificate.serialize_der()?;
        let key_der = certificate.serialize_private_key_der();

        // Create exclusively so another process cannot cause us to overwrite an
        // identity generated concurrently. A crash between writes is detected
        // as a partial identity on the next load.
        write_new_private(&cert_path, &cert_der, false)?;
        if let Err(error) = write_new_private(&key_path, &key_der, true) {
            let _ = fs::remove_file(&cert_path);
            return Err(error);
        }
        Ok(Self { cert_der, key_der })
    }

    /// Stable lowercase SHA-256 fingerprint of this node's certificate.
    pub fn node_id(&self) -> String {
        let fingerprint = Sha256::digest(&self.cert_der);
        fingerprint
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Build a TLS 1.3 server requiring a client certificate pinned in `peers`.
    pub fn server_config(&self, peers: &[Vec<u8>]) -> IdentityResult<Arc<ServerConfig>> {
        let roots = peer_roots(peers)?;
        let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots)).build()?;
        let config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .with_client_cert_verifier(verifier)
            .with_single_cert(
                vec![CertificateDer::from(self.cert_der.clone())],
                self.private_key(),
            )?;
        Ok(Arc::new(with_alpn_server(config)))
    }

    /// Build a TLS 1.3 client that trusts only certificates in `peers` and
    /// presents this identity for mutual authentication.
    pub fn client_config(&self, peers: &[Vec<u8>]) -> IdentityResult<Arc<ClientConfig>> {
        let roots = peer_roots(peers)?;
        let config = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .with_root_certificates(roots)
            .with_client_auth_cert(
                vec![CertificateDer::from(self.cert_der.clone())],
                self.private_key(),
            )?;
        let mut config = config;
        config.alpn_protocols = vec![ALPN.to_vec()];
        Ok(Arc::new(config))
    }

    fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.clone()))
    }
}

fn peer_roots(peers: &[Vec<u8>]) -> IdentityResult<RootCertStore> {
    let mut roots = RootCertStore::empty();
    for peer in peers {
        roots.add(CertificateDer::from(peer.clone()))?;
    }
    Ok(roots)
}

fn with_alpn_server(mut config: ServerConfig) -> ServerConfig {
    config.alpn_protocols = vec![ALPN.to_vec()];
    config
}

fn write_new_private(path: &Path, bytes: &[u8], private: bool) -> IdentityResult<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::ServerName;
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("vvf-identity-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn handshake(client: Arc<ClientConfig>, server: Arc<ServerConfig>) -> Result<(), String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let server_thread = thread::spawn(move || -> Result<(), String> {
            let (socket, _) = listener.accept().map_err(|e| e.to_string())?;
            let mut stream = rustls::StreamOwned::new(
                rustls::ServerConnection::new(server).map_err(|e| e.to_string())?,
                socket,
            );
            let mut byte = [0u8; 1];
            stream.read_exact(&mut byte).map_err(|e| e.to_string())?;
            Ok(())
        });
        let socket = TcpStream::connect(address).map_err(|e| e.to_string())?;
        let name = ServerName::try_from("vvf.local".to_owned()).map_err(|e| e.to_string())?;
        let mut stream = rustls::StreamOwned::new(
            rustls::ClientConnection::new(client, name).map_err(|e| e.to_string())?,
            socket,
        );
        stream.write_all(&[1]).map_err(|e| e.to_string())?;
        server_thread
            .join()
            .map_err(|_| "server thread panicked".to_owned())?
    }

    #[test]
    fn persists_identity_and_rejects_partial_files() {
        let dir = temp_dir("persist");
        let first = Identity::load_or_create(&dir).unwrap();
        let second = Identity::load_or_create(&dir).unwrap();
        assert_eq!(first.cert_der, second.cert_der);
        assert_eq!(first.key_der, second.key_der);
        assert_eq!(first.node_id(), second.node_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dir.join(KEY_FILE))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        fs::remove_file(dir.join(KEY_FILE)).unwrap();
        assert!(Identity::load_or_create(&dir).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mutually_pinned_peers_handshake_and_untrusted_peer_fails() {
        let base = temp_dir("tls");
        let a = Identity::load_or_create(&base.join("a")).unwrap();
        let b = Identity::load_or_create(&base.join("b")).unwrap();
        let stranger = Identity::load_or_create(&base.join("stranger")).unwrap();
        assert!(handshake(
            a.client_config(std::slice::from_ref(&b.cert_der)).unwrap(),
            b.server_config(std::slice::from_ref(&a.cert_der)).unwrap(),
        )
        .is_ok());
        assert!(handshake(
            stranger
                .client_config(std::slice::from_ref(&b.cert_der))
                .unwrap(),
            b.server_config(std::slice::from_ref(&a.cert_der)).unwrap(),
        )
        .is_err());
        let _ = fs::remove_dir_all(base);
    }
}
