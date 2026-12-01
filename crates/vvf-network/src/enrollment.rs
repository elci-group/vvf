//! Explicit one-use enrollment over a temporary TLS 1.3 endpoint.
//!
//! The user must compare the server's full certificate fingerprint through a
//! trusted channel. A 32-byte random token authorizes enrollment of one client
//! certificate; this endpoint never dispatches media operations.
use crate::{identity::Identity, Error};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, ServerConfig, SignatureScheme};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

const MAX_CERT: usize = 8192;
const MAX_TTL: Duration = Duration::from_secs(300);
const ATTEMPTS: usize = 5;
const REQUEST: &[u8; 8] = b"VVFPAIR1";
const RESPONSE: &[u8; 8] = b"VVFPAI1!";
const ALPN: &[u8] = b"vvf-pair/1";

/// Generate a token with the OS-backed random source used by rustls/ring.
/// Display only to the approving user; never put it into daemon logs.
pub fn generate_token() -> Result<[u8; 32], Error> {
    let mut token = [0; 32];
    rustls::crypto::ring::default_provider()
        .secure_random
        .fill(&mut token)
        .map_err(|_| "secure random source failed")?;
    Ok(token)
}

/// Serve one successful pairing, at most five attempts, for no more than five
/// minutes. The token is consumed when the certificate is durably recorded,
/// even if the final acknowledgement is lost. Generate a new token on restart.
pub fn serve_pairing(
    state: &Path,
    addr: SocketAddr,
    token: [u8; 32],
    timeout: Duration,
) -> Result<(), Error> {
    let identity = Identity::load_or_create(state)?;
    let listener = TcpListener::bind(addr)?;
    serve_listener(state, &identity, listener, token, timeout)
}

fn serve_listener(
    state: &Path,
    identity: &Identity,
    listener: TcpListener,
    token: [u8; 32],
    timeout: Duration,
) -> Result<(), Error> {
    if timeout.is_zero() || timeout > MAX_TTL || bool::from(token.ct_eq(&[0; 32])) {
        return Err("pairing lifetime/token invalid".into());
    }
    let config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(identity.cert_der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key_der.clone())),
        )?;
    let mut config = config;
    config.alpn_protocols = vec![ALPN.to_vec()];
    let config = Arc::new(config);
    listener.set_nonblocking(true)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or("pairing deadline overflow")?;
    let mut attempts = 0;
    while Instant::now() < deadline && attempts < ATTEMPTS {
        let (socket, _) = match listener.accept() {
            Ok(socket) => socket,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        attempts += 1;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        socket.set_nonblocking(false)?;
        let io_timeout = remaining.min(Duration::from_secs(5));
        socket.set_read_timeout(Some(io_timeout))?;
        socket.set_write_timeout(Some(io_timeout))?;
        // A socket timeout bounds gaps between reads, not a malicious trickle
        // during a TLS record. Independently close the socket at an absolute
        // handshake/request deadline so the offer's lifetime stays bounded.
        let watchdog_socket = socket.try_clone()?;
        let (stop, stopped) = std::sync::mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            if stopped.recv_timeout(io_timeout).is_err() {
                let _ = watchdog_socket.shutdown(std::net::Shutdown::Both);
            }
        });
        let connection = rustls::ServerConnection::new(config.clone())?;
        let mut stream = rustls::StreamOwned::new(connection, socket);
        // Every failed connection consumes one bounded attempt. No detailed
        // token/certificate errors are returned to unauthenticated clients.
        let result = accept_pairing(state, identity, &mut stream, &token, deadline);
        let _ = stop.send(());
        let _ = watchdog.join();
        if result.is_ok() {
            return Ok(());
        }
    }
    Err("pairing expired or attempt limit reached".into())
}

fn accept_pairing(
    state: &Path,
    identity: &Identity,
    stream: &mut (impl Read + Write),
    token: &[u8; 32],
    deadline: Instant,
) -> Result<(), Error> {
    let mut header = [0; 40];
    stream.read_exact(&mut header)?;
    if &header[..8] != REQUEST || !bool::from(header[8..].ct_eq(token)) {
        return Err("pairing denied".into());
    }
    let cert = read_certificate(stream)?;
    if Instant::now() >= deadline {
        return Err("pairing expired".into());
    }
    // Validate certificate encoding before granting future mutual-TLS trust.
    identity.client_config(std::slice::from_ref(&cert))?;
    persist_peer(state, &cert)?;
    // Persistence consumes the offer even when the acknowledgement cannot
    // reach the client. Otherwise a disconnect could reuse one token to pin
    // several identities. The client can start a fresh offer if uncertain.
    let _ = stream.write_all(RESPONSE).and_then(|_| stream.flush());
    Ok(())
}

/// Pair with a known fingerprint. The fingerprint is checked during TLS
/// certificate verification, before the secret token or client certificate is
/// transmitted. The presented certificate's signature, hostname and validity
/// are still verified by WebPKI; a fingerprint match alone is insufficient.
pub fn pair(
    state: &Path,
    addr: SocketAddr,
    expected_fingerprint: &str,
    token: [u8; 32],
) -> Result<String, Error> {
    let expected = normalize_node_id(expected_fingerprint)?;
    let identity = Identity::load_or_create(state)?;
    let verifier = Arc::new(FingerprintVerifier { expected });
    let mut config = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN.to_vec()];
    // No session cache: each enrollment must see and verify the certificate.
    config.resumption = rustls::client::Resumption::disabled();
    let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    let connection = rustls::ClientConnection::new(
        Arc::new(config),
        ServerName::try_from("vvf.local")?.to_owned(),
    )?;
    let mut stream = rustls::StreamOwned::new(connection, socket);
    stream.write_all(REQUEST)?;
    stream.write_all(&token)?;
    write_certificate(&mut stream, &identity.cert_der)?;
    stream.flush()?;
    let mut response = [0; 8];
    stream.read_exact(&mut response)?;
    if &response != RESPONSE {
        return Err("pairing denied".into());
    }
    let cert = stream
        .conn
        .peer_certificates()
        .and_then(|certs| certs.first())
        .ok_or("pairing server certificate absent")?;
    let node_id = persist_peer(state, cert.as_ref())?;
    Ok(node_id)
}

/// Remove one explicit pin. Transport adapters must also invalidate matching
/// cached configurations and close live sessions for immediate revocation.
pub fn revoke(state: &Path, node_id: &str) -> Result<bool, Error> {
    let id = normalize_node_id(node_id)?;
    let path = state.join("peers").join(format!("{id}.der"));
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn normalize_node_id(value: &str) -> Result<String, Error> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("node ID must be exactly 64 hexadecimal characters".into());
    }
    Ok(value.to_ascii_lowercase())
}

fn read_certificate(stream: &mut impl Read) -> Result<Vec<u8>, Error> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_CERT {
        return Err("pairing certificate size invalid".into());
    }
    let mut cert = vec![0; length];
    stream.read_exact(&mut cert)?;
    Ok(cert)
}

fn write_certificate(stream: &mut impl Write, cert: &[u8]) -> Result<(), Error> {
    if cert.is_empty() || cert.len() > MAX_CERT {
        return Err("pairing certificate size invalid".into());
    }
    stream.write_all(&(cert.len() as u32).to_be_bytes())?;
    stream.write_all(cert)?;
    Ok(())
}

fn persist_peer(state: &Path, cert: &[u8]) -> Result<String, Error> {
    if cert.is_empty() || cert.len() > MAX_CERT {
        return Err("pairing certificate size invalid".into());
    }
    let id = format!("{:x}", Sha256::digest(cert));
    let peers = state.join("peers");
    fs::create_dir_all(&peers)?;
    let path = peers.join(format!("{id}.der"));
    // Publish only a complete, synced certificate. The temporary filename has
    // no .der extension, so concurrent peer-store reloads cannot observe it.
    let nonce = format!("{:x}", Sha256::digest(generate_token()?));
    let temporary = peers.join(format!(".pending-{id}-{nonce}"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let result = (|| -> Result<(), Error> {
        file.write_all(cert)?;
        file.sync_all()?;
        drop(file);
        // Hard-link publication is atomic and cannot overwrite an existing
        // pin. Both files are in the same directory/filesystem.
        match fs::hard_link(&temporary, &path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if fs::metadata(&path)?.len() > MAX_CERT as u64 || fs::read(&path)? != cert {
                    return Err("existing peer pin differs".into());
                }
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    })();
    let _ = fs::remove_file(&temporary);
    result?;
    Ok(id)
}

#[derive(Debug)]
struct FingerprintVerifier {
    expected: String,
}
impl ServerCertVerifier for FingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if format!("{:x}", Sha256::digest(end_entity.as_ref())) != self.expected {
            return Err(rustls::Error::General(
                "pairing server fingerprint mismatch".into(),
            ));
        }
        let mut roots = RootCertStore::empty();
        roots.add(end_entity.clone().into_owned())?;
        let verifier = rustls::client::WebPkiServerVerifier::builder(Arc::new(roots))
            .build()
            .map_err(|error| rustls::Error::General(error.to_string()))?;
        verifier.verify_server_cert(end_entity, intermediates, name, ocsp, now)
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fn directory(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "vvf-pair-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }
    fn server(
        state: &Path,
        token: [u8; 32],
        ttl: Duration,
    ) -> (
        SocketAddr,
        String,
        std::thread::JoinHandle<Result<(), String>>,
    ) {
        let identity = Identity::load_or_create(state).unwrap();
        let fingerprint = identity.node_id();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let state = state.to_owned();
        let thread = std::thread::spawn(move || {
            serve_listener(&state, &identity, listener, token, ttl)
                .map_err(|error| error.to_string())
        });
        (address, fingerprint, thread)
    }
    #[test]
    fn pinned_pairing_rejects_wrong_pin_and_token_then_records_both_peers() {
        let base = directory("loopback");
        let worker = base.join("worker");
        let client = base.join("client");
        let token = generate_token().unwrap();
        assert_ne!(token, [0; 32]);
        let (address, fingerprint, thread) = server(&worker, token, Duration::from_secs(10));
        assert!(pair(&client, address, &"0".repeat(64), token).is_err());
        assert!(!client.join("peers").exists());
        assert!(pair(&client, address, &fingerprint, [7; 32]).is_err());
        assert!(!client.join("peers").exists());
        assert_eq!(
            pair(&client, address, &fingerprint, token).unwrap(),
            fingerprint
        );
        thread.join().unwrap().unwrap();
        let client_identity = Identity::load_or_create(&client).unwrap();
        assert_eq!(
            fs::read(
                worker
                    .join("peers")
                    .join(format!("{}.der", client_identity.node_id()))
            )
            .unwrap(),
            client_identity.cert_der
        );
        assert_eq!(
            fs::read(client.join("peers").join(format!("{fingerprint}.der"))).unwrap(),
            Identity::load_or_create(&worker).unwrap().cert_der
        );
        assert!(pair(&client, address, &fingerprint, token).is_err());
        assert!(revoke(&client, &fingerprint).unwrap());
        assert!(!revoke(&client, &fingerprint).unwrap());
        assert!(revoke(&client, "../cert.der").is_err());
        let _ = fs::remove_dir_all(base);
    }
    #[test]
    fn expiry_attempt_count_and_request_size_are_bounded() {
        let base = directory("bounds");
        let (address, _, thread) =
            server(&base.join("expires"), [1; 32], Duration::from_millis(20));
        assert!(thread.join().unwrap().is_err());
        assert!(TcpStream::connect(address).is_err());
        let (address, _, thread) = server(&base.join("attempts"), [1; 32], Duration::from_secs(10));
        for _ in 0..ATTEMPTS {
            drop(TcpStream::connect(address).unwrap());
        }
        assert!(thread.join().unwrap().is_err());
        assert!(read_certificate(&mut std::io::Cursor::new(
            (MAX_CERT as u32 + 1).to_be_bytes()
        ))
        .is_err());
        assert!(normalize_node_id(&"a".repeat(63)).is_err());
        assert!(normalize_node_id(&"z".repeat(64)).is_err());
        let identity = Identity::load_or_create(&base).unwrap();
        for (token, ttl) in [
            ([0; 32], Duration::from_secs(1)),
            ([1; 32], Duration::ZERO),
            ([1; 32], MAX_TTL + Duration::from_secs(1)),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            assert!(serve_listener(&base, &identity, listener, token, ttl).is_err());
        }
        let _ = fs::remove_dir_all(base);
    }
}
