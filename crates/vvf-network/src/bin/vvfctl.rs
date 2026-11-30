use std::{net::TcpStream, path::PathBuf, time::Duration};
use vvf_network::{identity::Identity, Error};
fn main() {
    if let Err(e) = run() {
        eprintln!("vvfctl: {e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("discover") {
        for peer in vvf_network::discovery::discover(Duration::from_secs(2))? {
            println!("{} {:?}:{}", peer.node_id, peer.addresses, peer.port);
        }
        return Ok(());
    }
    let state = PathBuf::from(value(&args, "--state").ok_or("--state DIR required")?);
    let identity = Identity::load_or_create(&state)?;
    match args.first().map(String::as_str) {
        Some("init") => println!(
            "node_id={}\ncertificate={}",
            identity.node_id(),
            state.join("cert.der").display()
        ),
        Some("trust") => {
            let bytes = std::fs::read(value(&args, "--cert").ok_or(
                "--cert PATH required; verify certificate out of band before enrollment",
            )?)?;
            if bytes.len() > 8192 {
                return Err("certificate too large".into());
            }
            // Parse and validate the certificate before persisting its pin.
            identity.client_config(std::slice::from_ref(&bytes))?;
            use sha2::{Digest, Sha256};
            let id = format!("{:x}", Sha256::digest(&bytes));
            let directory = state.join("peers");
            std::fs::create_dir_all(&directory)?;
            std::fs::write(directory.join(format!("{id}.der")), bytes)?;
            println!("trusted={id}");
        }
        Some("capabilities") | Some("encode") => {
            let addr = value(&args, "--peer")
                .ok_or("--peer IP:PORT required")?
                .parse()?;
            let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
            socket.set_read_timeout(Some(Duration::from_secs(30)))?;
            socket.set_write_timeout(Some(Duration::from_secs(30)))?;
            let config = identity.client_config(&vvf_network::read_peers(&state)?)?;
            let connection = rustls::ClientConnection::new(
                config,
                rustls::pki_types::ServerName::try_from("vvf.local")?.to_owned(),
            )?;
            let mut stream = rustls::StreamOwned::new(connection, socket);
            if args[0] == "capabilities" {
                println!(
                    "{}",
                    String::from_utf8(vvf_network::session::capabilities(&mut stream)?)?
                );
            } else {
                let path = value(&args, "--input").ok_or("--input RGBV required")?;
                let out = value(&args, "--output").ok_or("--output VVF required")?;
                if std::fs::metadata(path)?.len() > 8 * 1024 * 1024 {
                    return Err("source exceeds 8MiB".into());
                }
                let mut bytes = Vec::new();
                use std::io::Read;
                std::fs::File::open(path)?
                    .take(8 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > 8 * 1024 * 1024 {
                    return Err("source exceeds 8MiB".into());
                }
                let result = vvf_network::session::encode(&mut stream, &bytes)?;
                // Verify computational correctness against local source before writing.
                let limits = vvf_core::Limits::default();
                let video = vvf_verify::source_parse(&bytes, &limits)?;
                vvf_compiler::tiled::verify_brick(&result, &video, 0, &limits)?;
                use std::io::Write;
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(out)?;
                file.write_all(&result)?;
                println!("verified_bytes={}", result.len());
            }
        }
        _ => {
            return Err(
                "usage: vvfctl init|trust|capabilities|encode --state DIR ...; vvfctl discover"
                    .into(),
            )
        }
    }
    Ok(())
}
fn value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
}
