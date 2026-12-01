use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use vvf_network::{identity::Identity, transport::Transport, Error};
fn main() {
    if let Err(e) = run() {
        eprintln!("vvfctl: {e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|s| s == "--help") {
        println!("vvfctl init|trust|pair|revoke|peers|discover|capabilities|encode|decode --state DIR [--peer auto|IP:PORT] [--transport auto|quic|tcp] [--backend scalar|packed|gpu|auto] [--input PATH --output PATH]");
        return Ok(());
    }
    if args[0] == "discover" {
        for peer in vvf_network::discovery::discover(Duration::from_secs(2))? {
            println!("{} {:?}:{}", peer.node_id, peer.addresses, peer.port);
        }
        return Ok(());
    }
    let state = PathBuf::from(value(&args, "--state").ok_or("--state DIR required")?);
    let identity = Identity::load_or_create(&state)?;
    match args[0].as_str() {
        "init" => println!(
            "node_id={}\ncertificate={}",
            identity.node_id(),
            state.join("cert.der").display()
        ),
        "peers" => {
            use sha2::{Digest, Sha256};
            for cert in vvf_network::read_peers(&state)? {
                println!("{:x}", Sha256::digest(&cert));
            }
        }
        "revoke" => {
            let id = value(&args, "--node").ok_or("--node FINGERPRINT required")?;
            println!("revoked={}", vvf_network::enrollment::revoke(&state, id)?);
        }
        "pair" => {
            let addr = resolve(value(&args, "--peer").ok_or("--peer IP:PAIRING_PORT required")?)?;
            let pin = value(&args, "--fingerprint")
                .ok_or("--fingerprint required; compare with worker through trusted channel")?;
            let text = value(&args, "--code").ok_or("--code required")?;
            if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("pairing code must contain 64 hex characters".into());
            }
            let mut token = [0; 32];
            for (i, b) in token.iter_mut().enumerate() {
                *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)?;
            }
            println!(
                "paired={}",
                vvf_network::enrollment::pair(&state, addr, pin, token)?
            );
        }
        "trust" => {
            let bytes = read_bounded(
                Path::new(value(&args, "--cert").ok_or("--cert PATH required")?),
                8192,
            )?;
            identity.client_config(std::slice::from_ref(&bytes))?;
            use sha2::{Digest, Sha256};
            let id = format!("{:x}", Sha256::digest(&bytes));
            let directory = state.join("peers");
            std::fs::create_dir_all(&directory)?;
            std::fs::write(directory.join(format!("{id}.der")), bytes)?;
            println!("trusted={id}");
        }
        "capabilities" | "encode" | "decode" => {
            if args.iter().any(|arg| arg == "--backend") && args[0] != "decode" {
                return Err("--backend is only valid with decode".into());
            }
            let selected = value(&args, "--peer").unwrap_or("auto");
            let addresses = if selected == "auto" {
                let mut found = Vec::new();
                use sha2::{Digest, Sha256};
                let pins: Vec<_> = vvf_network::read_peers(&state)?
                    .iter()
                    .map(|c| format!("{:x}", Sha256::digest(c)))
                    .collect();
                for peer in vvf_network::discovery::discover(Duration::from_secs(2))? {
                    if pins.contains(&peer.node_id) {
                        for ip in &peer.addresses {
                            found.push(SocketAddr::new(*ip, peer.port));
                        }
                    }
                }
                found.sort();
                found.dedup();
                if found.is_empty() {
                    return Err("no enrolled workers discovered".into());
                }
                found.truncate(16);
                found
            } else {
                vec![resolve(selected)?]
            };
            let transport = match value(&args, "--transport").unwrap_or("auto") {
                "auto" => Transport::Auto,
                "quic" => Transport::Quic,
                "tcp" => Transport::Tcp,
                _ => return Err("transport must be auto|quic|tcp".into()),
            };
            let source = if args[0] != "capabilities" {
                Some(read_bounded(
                    Path::new(value(&args, "--input").ok_or("--input required")?),
                    8 * 1024 * 1024,
                )?)
            } else {
                None
            };
            let request = match args[0].as_str() {
                "capabilities" => vvf_network::session::capabilities_request()?,
                "encode" => vvf_network::session::encode_request(source.as_ref().unwrap())?,
                _ => match value(&args, "--backend") {
                    None => vvf_network::session::decode_request(source.as_ref().unwrap())?,
                    Some(backend) => vvf_network::session::decode_request_with_backend(
                        source.as_ref().unwrap(),
                        backend,
                    )?,
                },
            };
            let response = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(async {
                    let mut last_error: Option<Error> = None;
                    for addr in addresses {
                        match vvf_network::transport::Client::connect(&state, addr, transport).await
                        {
                            Ok(mut client) => return client.request(request).await,
                            Err(error) => last_error = Some(error),
                        }
                    }
                    Err(last_error.unwrap_or_else(|| "no reachable enrolled workers".into()))
                })?;
            if args[0] == "capabilities" {
                println!(
                    "{}",
                    String::from_utf8(vvf_network::session::capabilities_response(&response)?)?
                );
            } else {
                let result = if args[0] == "encode" {
                    let result = vvf_network::session::encode_response(&response)?;
                    let limits = vvf_core::Limits::default();
                    let video = vvf_verify::source_parse(source.as_ref().unwrap(), &limits)?;
                    vvf_compiler::tiled::verify_brick(&result, &video, 0, &limits)?;
                    result
                } else {
                    let result = vvf_network::session::decode_response(&response)?;
                    let limits = vvf_core::Limits::default();
                    let scene = vvf_container::parse_scene(source.as_ref().unwrap(), &limits)?;
                    let count = scene.field.frame_count;
                    let expected = vvf_decoder::Decoder::new_scene(scene, limits)?
                        .decode_sequence(0, count)?;
                    if vvf_verify::source_encode(&expected, &limits)? != result {
                        return Err("remote decode differs from local reference".into());
                    }
                    result
                };
                use std::io::Write;
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(value(&args, "--output").ok_or("--output required")?)?;
                out.write_all(&result)?;
                println!("result_bytes={}", result.len());
            }
        }
        _ => return Err("unknown command".into()),
    }
    Ok(())
}
fn resolve(text: &str) -> Result<SocketAddr, Error> {
    use std::net::ToSocketAddrs;
    Ok(text
        .to_socket_addrs()?
        .next()
        .ok_or("no peer address resolved")?)
}
fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err("input exceeds limit".into());
    }
    Ok(bytes)
}
fn value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
}
