use std::{net::TcpListener, path::PathBuf, time::Duration};
use vvf_network::{identity::Identity, Error};
fn main() {
    if let Err(e) = run() {
        eprintln!("vvfd: {e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let state = value(&args, "--state")
        .map(PathBuf::from)
        .ok_or("--state DIR required")?;
    let identity = Identity::load_or_create(&state)?;
    if args.first().map(String::as_str) == Some("init") {
        println!(
            "node_id={}\ncertificate={}",
            identity.node_id(),
            state.join("cert.der").display()
        );
        return Ok(());
    }
    if args.first().map(String::as_str) != Some("serve") {
        return Err(
            "usage: vvfd init|serve --state DIR [--lan] [--listen IP:PORT] [--once]".into(),
        );
    }
    let peers = vvf_network::read_peers(&state)?;
    if peers.is_empty() {
        return Err(
            "enroll at least one client certificate using vvfctl trust before serving".into(),
        );
    }
    let config = identity.server_config(&peers)?;
    let lan = args.iter().any(|s| s == "--lan");
    let listen = value(&args, "--listen").unwrap_or(if lan {
        "0.0.0.0:7443"
    } else {
        "127.0.0.1:7443"
    });
    let listener = TcpListener::bind(listen)?;
    if !lan && !listener.local_addr()?.ip().is_loopback() {
        return Err("non-loopback bind requires --lan".into());
    }
    let _advertisement = if lan {
        Some(vvf_network::discovery::advertise(
            &identity.node_id(),
            listener.local_addr()?.port(),
        )?)
    } else {
        None
    };
    println!(
        "node_id={} listen={}",
        identity.node_id(),
        listener.local_addr()?
    );
    // Serial execution is deliberately bounded to one operation at a time.
    for socket in listener.incoming() {
        let socket = socket?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        socket.set_write_timeout(Some(Duration::from_secs(10)))?;
        let connection = rustls::ServerConnection::new(config.clone())?;
        let mut stream = rustls::StreamOwned::new(connection, socket);
        if let Err(e) = vvf_network::session::handle_connection(&mut stream) {
            eprintln!("session rejected: {e}");
        }
        if args.iter().any(|s| s == "--once") {
            break;
        }
    }
    Ok(())
}
fn value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
}
