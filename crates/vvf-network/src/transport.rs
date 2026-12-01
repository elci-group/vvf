//! Bounded authenticated QUIC and TLS/TCP transport. Peer pins are reloaded for
//! each connection and checked again during established sessions. There is no
//! 0-RTT workload execution: clients await the authenticated handshake.
use crate::{identity::Identity, Error};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::Semaphore,
};

pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024 + 52;
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transport {
    Auto,
    Quic,
    Tcp,
}
impl std::str::FromStr for Transport {
    type Err = Error;
    fn from_str(value: &str) -> Result<Self, Error> {
        match value {
            "auto" => Ok(Self::Auto),
            "quic" => Ok(Self::Quic),
            "tcp" | "tls-tcp" => Ok(Self::Tcp),
            _ => Err("transport must be auto, quic or tcp".into()),
        }
    }
}

// Configs retain rustls ticket/session caches across reconnects. A changed
// pin set replaces the entry, so resumption cannot bypass peer revocation.
struct CachedConfig {
    state: PathBuf,
    node: String,
    peers: Vec<Vec<u8>>,
    server: Option<Arc<rustls::ServerConfig>>,
    client: Option<Arc<rustls::ClientConfig>>,
}
static CONFIGS: std::sync::OnceLock<std::sync::Mutex<Vec<CachedConfig>>> =
    std::sync::OnceLock::new();
fn cached_config(state: &Path, identity: &Identity, server: bool) -> Result<CachedTls, Error> {
    let mut peers = crate::read_peers(state)?;
    peers.sort();
    if peers.is_empty() {
        return Err("enroll at least one peer before connecting".into());
    }
    let mut cache = CONFIGS
        .get_or_init(|| std::sync::Mutex::new(Vec::new()))
        .lock()
        .map_err(|_| "TLS config cache poisoned")?;
    let node = identity.node_id();
    let index = cache
        .iter()
        .position(|entry| entry.state == state && entry.node == node);
    let index = match index {
        Some(index) => index,
        None => {
            if cache.len() >= 16 {
                cache.remove(0);
            }
            cache.push(CachedConfig {
                state: state.to_owned(),
                node,
                peers: Vec::new(),
                server: None,
                client: None,
            });
            cache.len() - 1
        }
    };
    let entry = &mut cache[index];
    if entry.peers != peers {
        entry.peers = peers;
        entry.server = None;
        entry.client = None;
    }
    if server {
        if entry.server.is_none() {
            entry.server = Some(identity.server_config(&entry.peers)?);
        }
        Ok(CachedTls::Server(
            entry
                .server
                .as_ref()
                .ok_or("server config unavailable")?
                .clone(),
        ))
    } else {
        if entry.client.is_none() {
            entry.client = Some(identity.client_config(&entry.peers)?);
        }
        Ok(CachedTls::Client(
            entry
                .client
                .as_ref()
                .ok_or("client config unavailable")?
                .clone(),
        ))
    }
}
enum CachedTls {
    Server(Arc<rustls::ServerConfig>),
    Client(Arc<rustls::ClientConfig>),
}
fn server_tls(state: &Path, identity: &Identity) -> Result<Arc<rustls::ServerConfig>, Error> {
    match cached_config(state, identity, true)? {
        CachedTls::Server(config) => Ok(config),
        _ => Err("server config mismatch".into()),
    }
}
fn client_tls(state: &Path, identity: &Identity) -> Result<Arc<rustls::ClientConfig>, Error> {
    match cached_config(state, identity, false)? {
        CachedTls::Client(config) => Ok(config),
        _ => Err("client config mismatch".into()),
    }
}

fn quic_server(state: &Path, identity: &Identity) -> Result<quinn::ServerConfig, Error> {
    let tls = server_tls(state, identity)?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(
        quinn::crypto::rustls::QuicServerConfig::try_from((*tls).clone())?,
    ));
    let mut transport = quinn::TransportConfig::default();
    transport.max_concurrent_bidi_streams(4u32.into());
    transport.max_concurrent_uni_streams(0u32.into());
    transport.max_idle_timeout(Some(Duration::from_secs(35).try_into()?));
    config.transport_config(Arc::new(transport));
    Ok(config)
}

async fn read_message(reader: &mut (impl AsyncRead + Unpin)) -> Result<Vec<u8>, Error> {
    let length = reader.read_u32().await? as usize;
    if !(52..=MAX_MESSAGE_BYTES).contains(&length) {
        return Err("transport message length exceeds limits".into());
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length)?;
    bytes.resize(length, 0);
    reader.read_exact(&mut bytes).await?;
    Ok(bytes)
}
async fn write_message(writer: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<(), Error> {
    if !(52..=MAX_MESSAGE_BYTES).contains(&bytes.len()) {
        return Err("transport message length exceeds limits".into());
    }
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(bytes).await?;
    writer.flush().await?;
    Ok(())
}

fn trusted(state: &Path, certificate: &[u8]) -> Result<bool, Error> {
    Ok(crate::read_peers(state)?
        .iter()
        .any(|peer| peer == certificate))
}
async fn revoked(state: PathBuf, certificate: Vec<u8>) {
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if !trusted(&state, &certificate).unwrap_or(false) {
            return;
        }
    }
}
async fn dispatch(bytes: Vec<u8>, jobs: Arc<Semaphore>) -> Result<Vec<u8>, Error> {
    // TASK_OFFER is the allowlisted compute class. Control requests never wait
    // behind source computation; independent QUIC streams carry each request.
    let compute = bytes.get(4..6) == Some(&[0, 10]);
    let permit = if compute {
        Some(jobs.acquire_owned().await?)
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::session::handle_bytes(&bytes)
    })
    .await?
}

/// A reusable authenticated client. QUIC calls use independent bidirectional
/// streams; TCP calls are ordered on one reliable stream. No workload retries
/// are performed by this layer: an ambiguous operation failure is returned.
pub struct Client {
    inner: ClientTransport,
}
enum ClientTransport {
    Quic {
        endpoint: quinn::Endpoint,
        connection: quinn::Connection,
    },
    Tcp(Box<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>),
}
impl Client {
    pub async fn connect(
        state: &Path,
        address: SocketAddr,
        transport: Transport,
    ) -> Result<Self, Error> {
        let identity = Identity::load_or_create(state)?;
        let tls = client_tls(state, &identity)?;
        if transport != Transport::Tcp {
            let bind: SocketAddr = if address.is_ipv6() {
                "[::]:0"
            } else {
                "0.0.0.0:0"
            }
            .parse()?;
            let mut endpoint = quinn::Endpoint::client(bind)?;
            endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(
                quinn::crypto::rustls::QuicClientConfig::try_from((*tls).clone())?,
            )));
            let connecting = endpoint.connect(address, "vvf.local")?;
            match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
                Ok(Ok(connection)) => {
                    let certificate = connection
                        .peer_identity()
                        .ok_or("QUIC server identity unavailable")?
                        .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
                        .map_err(|_| "QUIC server identity type")?
                        .first()
                        .ok_or("QUIC server certificate missing")?
                        .to_vec();
                    if !trusted(state, &certificate)? {
                        connection.close(1u32.into(), b"untrusted");
                        return Err("server certificate is not exactly pinned".into());
                    }
                    return Ok(Self {
                        inner: ClientTransport::Quic {
                            endpoint,
                            connection,
                        },
                    });
                }
                Ok(Err(error)) => {
                    // A TLS/authentication or protocol failure must never silently
                    // downgrade to TCP. Only a timed-out/unreachable endpoint can.
                    if transport == Transport::Quic
                        || !matches!(error, quinn::ConnectionError::TimedOut)
                    {
                        return Err(error.into());
                    }
                }
                Err(error) if transport == Transport::Quic => return Err(error.into()),
                Err(_) => {}
            }
        }
        let socket = tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect(address))
            .await??;
        let name = rustls::pki_types::ServerName::try_from("vvf.local")?.to_owned();
        let stream = tokio::time::timeout(
            CONNECT_TIMEOUT,
            tokio_rustls::TlsConnector::from(tls).connect(name, socket),
        )
        .await??;
        let certificate = stream
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|certs| certs.first())
            .ok_or("TCP server certificate missing")?;
        if !trusted(state, certificate.as_ref())? {
            return Err("server certificate is not exactly pinned".into());
        }
        Ok(Self {
            inner: ClientTransport::Tcp(Box::new(stream)),
        })
    }
    /// Share one authenticated QUIC connection for concurrent independent
    /// requests. TCP has one ordered stream and cannot be cloned this way.
    pub fn multiplexed(&self) -> Result<Self, Error> {
        match &self.inner {
            ClientTransport::Quic {
                endpoint,
                connection,
            } => Ok(Self {
                inner: ClientTransport::Quic {
                    endpoint: endpoint.clone(),
                    connection: connection.clone(),
                },
            }),
            ClientTransport::Tcp(_) => {
                Err("TCP requests must use the ordered client stream".into())
            }
        }
    }
    /// Up to four requests share a QUIC connection on independent streams.
    /// Results retain caller order; the TCP fallback executes them in order.
    pub async fn request_many(&mut self, messages: Vec<Vec<u8>>) -> Result<Vec<Vec<u8>>, Error> {
        if messages.len() > 4
            || messages
                .iter()
                .any(|bytes| !(52..=MAX_MESSAGE_BYTES).contains(&bytes.len()))
        {
            return Err("request batch exceeds transport limits".into());
        }
        if matches!(self.inner, ClientTransport::Tcp(_)) {
            let mut responses = Vec::with_capacity(messages.len());
            for bytes in messages {
                responses.push(self.request(bytes).await?);
            }
            return Ok(responses);
        }
        let mut tasks = tokio::task::JoinSet::new();
        let mut responses = vec![None; messages.len()];
        for (index, bytes) in messages.into_iter().enumerate() {
            let mut client = self.multiplexed()?;
            tasks.spawn(async move { Ok::<_, Error>((index, client.request(bytes).await?)) });
        }
        while let Some(result) = tasks.join_next().await {
            let (index, response) = result??;
            responses[index] = Some(response);
        }
        responses
            .into_iter()
            .map(|response| response.ok_or_else(|| "missing transport batch response".into()))
            .collect()
    }
    pub async fn request(&mut self, bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
        tokio::time::timeout(IO_TIMEOUT, async {
            match &mut self.inner {
                ClientTransport::Quic {
                    endpoint,
                    connection,
                } => {
                    // Keeping the endpoint alive is essential to the connection.
                    let _endpoint = endpoint;
                    let (mut send, mut recv) = connection.open_bi().await?;
                    write_message(&mut send, &bytes).await?;
                    send.finish()?;
                    let result = read_message(&mut recv).await?;
                    Ok::<_, Error>(result)
                }
                ClientTransport::Tcp(stream) => {
                    write_message(stream, &bytes).await?;
                    read_message(stream).await
                }
            }
        })
        .await?
    }
}

pub async fn request(
    state: &Path,
    address: SocketAddr,
    transport: Transport,
    bytes: Vec<u8>,
) -> Result<Vec<u8>, Error> {
    Client::connect(state, address, transport)
        .await?
        .request(bytes)
        .await
}

/// Serve both UDP/QUIC and TCP/TLS when Auto is selected, on the same numeric
/// port. Capacity is capped at sixteen sessions, sixteen active request buffers,
/// four compute operations and four bidirectional streams per QUIC connection.
pub async fn serve(
    state: PathBuf,
    address: SocketAddr,
    once: bool,
    transport: Transport,
) -> Result<(), Error> {
    // Resolve an ephemeral port once so Auto's UDP and TCP listeners share it.
    let address = if address.port() == 0 {
        std::net::TcpListener::bind(address)?.local_addr()?
    } else {
        address
    };
    let identity = Identity::load_or_create(&state)?;
    let peers = crate::read_peers(&state)?;
    if peers.is_empty() {
        return Err("enroll at least one peer before serving".into());
    }
    let sessions = Arc::new(Semaphore::new(16));
    let requests = Arc::new(Semaphore::new(16));
    let jobs = Arc::new(Semaphore::new(4));
    match transport {
        Transport::Quic => {
            serve_quic(state, identity, address, once, sessions, requests, jobs).await
        }
        Transport::Tcp => serve_tcp(state, identity, address, once, sessions, requests, jobs).await,
        Transport::Auto => {
            tokio::select! {
                result = serve_quic(state.clone(), identity.clone(), address, once, sessions.clone(), requests.clone(), jobs.clone()) => result,
                result = serve_tcp(state, identity, address, once, sessions, requests, jobs) => result,
            }
        }
    }
}

async fn serve_quic(
    state: PathBuf,
    identity: Identity,
    address: SocketAddr,
    once: bool,
    sessions: Arc<Semaphore>,
    requests: Arc<Semaphore>,
    jobs: Arc<Semaphore>,
) -> Result<(), Error> {
    let initial = quic_server(&state, &identity)?;
    let endpoint = quinn::Endpoint::server(initial, address)?;
    println!("listen={} transport=quic", endpoint.local_addr()?);
    loop {
        let incoming = endpoint.accept().await.ok_or("QUIC endpoint closed")?;
        let Ok(permit) = sessions.clone().try_acquire_owned() else {
            incoming.refuse();
            continue;
        };
        let config = match quic_server(&state, &identity) {
            Ok(config) => config,
            Err(_) => {
                incoming.refuse();
                continue;
            }
        };
        let state = state.clone();
        let requests = requests.clone();
        let jobs = jobs.clone();
        let task = async move {
            let _permit = permit;
            let connection =
                tokio::time::timeout(CONNECT_TIMEOUT, incoming.accept_with(Arc::new(config))?)
                    .await??;
            let certificate = connection
                .peer_identity()
                .ok_or("QUIC peer identity unavailable")?
                .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
                .map_err(|_| "QUIC peer identity type")?
                .first()
                .ok_or("QUIC peer certificate missing")?
                .to_vec();
            if !trusted(&state, &certificate)? {
                connection.close(1u32.into(), b"revoked");
                return Err("peer revoked".into());
            }
            let activity = async {
                loop {
                    let (mut send, mut recv) = connection.accept_bi().await?;
                    let request_permit = requests.clone().acquire_owned().await?;
                    let jobs = jobs.clone();
                    let task_state = state.clone();
                    let task_certificate = certificate.clone();
                    let operation = async move {
                        let _permit = request_permit;
                        let bytes =
                            tokio::time::timeout(IO_TIMEOUT, read_message(&mut recv)).await??;
                        if !trusted(&task_state, &task_certificate)? {
                            return Err("peer revoked".into());
                        }
                        let response = dispatch(bytes, jobs).await?;
                        if !trusted(&task_state, &task_certificate)? {
                            return Err("peer revoked".into());
                        }
                        tokio::time::timeout(IO_TIMEOUT, write_message(&mut send, &response))
                            .await??;
                        send.finish()?;
                        tokio::time::timeout(IO_TIMEOUT, send.stopped()).await??;
                        Ok::<_, Error>(())
                    };
                    if once {
                        operation.await?;
                        return Ok::<_, Error>(());
                    }
                    tokio::spawn(async move {
                        if let Err(error) = operation.await {
                            eprintln!("QUIC request rejected: {error}");
                        }
                    });
                }
            };
            tokio::select! {
                result = activity => result,
                _ = revoked(state.clone(), certificate.clone()) => { connection.close(1u32.into(), b"revoked"); Err("peer revoked".into()) }
            }
        };
        if once {
            let result = task.await;
            endpoint.close(0u32.into(), b"request complete");
            return result;
        }
        tokio::spawn(async move {
            if let Err(error) = task.await {
                eprintln!("QUIC session rejected: {error}");
            }
        });
    }
}

async fn serve_tcp(
    state: PathBuf,
    identity: Identity,
    address: SocketAddr,
    once: bool,
    sessions: Arc<Semaphore>,
    requests: Arc<Semaphore>,
    jobs: Arc<Semaphore>,
) -> Result<(), Error> {
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("listen={} transport=tls-tcp", listener.local_addr()?);
    loop {
        let (socket, _) = listener.accept().await?;
        let Ok(permit) = sessions.clone().try_acquire_owned() else {
            drop(socket);
            continue;
        };
        let config = match server_tls(&state, &identity) {
            Ok(config) => config,
            Err(_) => {
                drop(socket);
                continue;
            }
        };
        let state = state.clone();
        let requests = requests.clone();
        let jobs = jobs.clone();
        let task = async move {
            let _permit = permit;
            let mut stream = tokio::time::timeout(
                CONNECT_TIMEOUT,
                tokio_rustls::TlsAcceptor::from(config).accept(socket),
            )
            .await??;
            let certificate = stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|certs| certs.first())
                .ok_or("TCP peer certificate missing")?
                .to_vec();
            if !trusted(&state, &certificate)? {
                return Err("peer revoked".into());
            }
            let activity = async {
                loop {
                    let _request = requests.clone().acquire_owned().await?;
                    let bytes =
                        tokio::time::timeout(IO_TIMEOUT, read_message(&mut stream)).await??;
                    let response = dispatch(bytes, jobs.clone()).await?;
                    if !trusted(&state, &certificate)? {
                        return Err("peer revoked".into());
                    }
                    tokio::time::timeout(IO_TIMEOUT, write_message(&mut stream, &response))
                        .await??;
                    if once {
                        return Ok::<_, Error>(());
                    }
                }
            };
            tokio::select! { result = activity => result, _ = revoked(state.clone(), certificate.clone()) => Err("peer revoked".into()) }
        };
        if once {
            return task.await;
        }
        tokio::spawn(async move {
            if let Err(error) = task.await {
                eprintln!("TCP session rejected: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static UNIQUE: AtomicU64 = AtomicU64::new(0);
    fn hello() -> Vec<u8> {
        crate::session::capabilities_request().unwrap()
    }
    fn states() -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let directory = std::env::temp_dir().join(format!(
            "vvf-transports-{}-{}",
            std::process::id(),
            UNIQUE.fetch_add(1, Ordering::Relaxed)
        ));
        let worker = directory.join("worker");
        let client = directory.join("client");
        let stranger = directory.join("stranger");
        let worker_identity = Identity::load_or_create(&worker).unwrap();
        let client_identity = Identity::load_or_create(&client).unwrap();
        Identity::load_or_create(&stranger).unwrap();
        for path in [&worker, &client, &stranger] {
            std::fs::create_dir_all(path.join("peers")).unwrap();
        }
        std::fs::write(worker.join("peers/client.der"), &client_identity.cert_der).unwrap();
        std::fs::write(client.join("peers/worker.der"), &worker_identity.cert_der).unwrap();
        std::fs::write(stranger.join("peers/worker.der"), &worker_identity.cert_der).unwrap();
        (directory, worker, client, stranger)
    }
    fn free_address() -> SocketAddr {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        socket.local_addr().unwrap()
    }
    async fn exercise(transport: Transport) {
        let (directory, worker, client, stranger) = states();
        let address = free_address();
        let server = tokio::spawn(serve(worker.clone(), address, false, transport));
        tokio::time::sleep(Duration::from_millis(100)).await;
        let message = hello();
        let expected = crate::session::handle_bytes(&message).unwrap();
        let mut connection = Client::connect(&client, address, transport).await.unwrap();
        assert_eq!(connection.request(message.clone()).await.unwrap(), expected);
        assert_eq!(connection.request(message.clone()).await.unwrap(), expected);
        if transport == Transport::Quic {
            let mut other = connection.multiplexed().unwrap();
            let (one, two) = tokio::join!(
                connection.request(message.clone()),
                other.request(message.clone())
            );
            assert_eq!(one.unwrap(), expected);
            assert_eq!(two.unwrap(), expected);
        }
        assert_eq!(
            connection
                .request_many(vec![message.clone(), message.clone()])
                .await
                .unwrap(),
            vec![expected.clone(), expected.clone()]
        );
        assert!(connection
            .request_many(vec![message.clone(); 5])
            .await
            .is_err());
        let mut reconnect = Client::connect(&client, address, transport).await.unwrap();
        assert_eq!(reconnect.request(message.clone()).await.unwrap(), expected);
        // The server must reject an unpinned client, even when it trusts server.
        assert!(request(&stranger, address, transport, message.clone())
            .await
            .is_err());
        std::fs::remove_file(worker.join("peers/client.der")).unwrap();
        tokio::time::sleep(Duration::from_millis(750)).await;
        assert!(connection.request(message).await.is_err());
        assert!(request(&client, address, transport, hello()).await.is_err());
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(directory);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tcp_reuses_authenticated_connection_and_applies_live_revocation() {
        tokio::time::timeout(Duration::from_secs(12), exercise(Transport::Tcp))
            .await
            .unwrap();
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn quic_reuses_authenticated_connection_and_applies_live_revocation() {
        tokio::time::timeout(Duration::from_secs(12), exercise(Transport::Quic))
            .await
            .unwrap();
    }
    #[tokio::test]
    async fn rejects_transport_lengths_before_allocating_payload() {
        let mut reader = &b"\xff\xff\xff\xff"[..];
        assert!(read_message(&mut reader).await.is_err());
        assert!(reader.is_empty());
        assert!(write_message(&mut Vec::new(), &[0; 51]).await.is_err());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn auto_falls_back_to_tcp_without_retrying_a_workload() {
        let (directory, worker, client, _) = states();
        let address = free_address();
        let server = tokio::spawn(serve(worker, address, false, Transport::Tcp));
        tokio::time::sleep(Duration::from_millis(100)).await;
        let bytes = hello();
        let expected = crate::session::handle_bytes(&bytes).unwrap();
        assert_eq!(
            request(&client, address, Transport::Auto, bytes)
                .await
                .unwrap(),
            expected
        );
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(directory);
    }
}
