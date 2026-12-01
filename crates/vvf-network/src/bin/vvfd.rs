use std::{net::SocketAddr, path::PathBuf, time::Duration};
use vvf_network::{identity::Identity, transport::Transport, Error};
fn main() {
    if let Err(e) = run() {
        eprintln!("vvfd: {e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|s| s == "--help") {
        println!("vvfd init|serve|pair-offer --state DIR [--lan] [--listen IP:PORT] [--transport auto|quic|tcp] [--once]");
        return Ok(());
    }
    let state = PathBuf::from(value(&args, "--state").ok_or("--state DIR required")?);
    let identity = Identity::load_or_create(&state)?;
    if args[0] == "init" {
        println!(
            "node_id={}\ncertificate={}",
            identity.node_id(),
            state.join("cert.der").display()
        );
        return Ok(());
    }
    let lan = args.iter().any(|s| s == "--lan");
    let port = if args[0] == "pair-offer" { 7444 } else { 7443 };
    let default_addr = format!("{}:{port}", if lan { "0.0.0.0" } else { "127.0.0.1" });
    let addr: SocketAddr = value(&args, "--listen").unwrap_or(&default_addr).parse()?;
    if !lan && !addr.ip().is_loopback() {
        return Err("non-loopback bind requires --lan".into());
    }
    if args[0] == "pair-offer" {
        let token = vvf_network::enrollment::generate_token()?;
        let code: String = token.iter().map(|b| format!("{b:02x}")).collect();
        println!(
            "node_id={}\npairing_code={code}\npairing_address={addr}",
            identity.node_id()
        );
        return vvf_network::enrollment::serve_pairing(
            &state,
            addr,
            token,
            Duration::from_secs(180),
        );
    }
    if args[0] != "serve" {
        return Err("unknown command".into());
    }
    let transport = match value(&args, "--transport").unwrap_or("auto") {
        "auto" => Transport::Auto,
        "quic" => Transport::Quic,
        "tcp" => Transport::Tcp,
        _ => return Err("transport must be auto|quic|tcp".into()),
    };
    let _tcp_ad = if lan && !matches!(transport, Transport::Quic) {
        Some(vvf_network::discovery::advertise(
            &identity.node_id(),
            addr.port(),
        )?)
    } else {
        None
    };
    let _quic_ad = if lan && !matches!(transport, Transport::Tcp) {
        Some(vvf_network::discovery::advertise_quic(
            &identity.node_id(),
            addr.port(),
        )?)
    } else {
        None
    };
    println!("node_id={}", identity.node_id());
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(vvf_network::transport::serve(
            state,
            addr,
            args.iter().any(|s| s == "--once"),
            transport,
        ))
}
fn value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
}
