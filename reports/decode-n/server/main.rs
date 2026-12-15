// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Dependency-free local static report server. Bind only to loopback.
use std::{
    env,
    fs::File,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};

fn respond(stream: &mut TcpStream, status: &str, text: &str) {
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
}

fn path_decode(value: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut source = value.bytes();
    while let Some(byte) = source.next() {
        if byte == b'%' {
            let a = (source.next()? as char).to_digit(16)?;
            let b = (source.next()? as char).to_digit(16)?;
            bytes.push((a * 16 + b) as u8);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

fn handle(mut stream: TcpStream, root: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut request = Vec::new();
    let mut chunk = [0u8; 2048];
    while request.len() < 8192 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&chunk[..n]),
        }
        if request.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&request);
    let mut first = text.lines().next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default();
    if method != "GET" && method != "HEAD" {
        respond(
            &mut stream,
            "405 Method Not Allowed",
            "GET or HEAD required",
        );
        return;
    }
    let raw = first.next().unwrap_or("/").split('?').next().unwrap_or("/");
    let Some(decoded) = path_decode(raw) else {
        respond(&mut stream, "400 Bad Request", "Invalid path");
        return;
    };
    if !decoded.starts_with('/')
        || decoded.contains('\0')
        || decoded.contains('\\')
        || decoded.split('/').any(|p| p == "..")
    {
        respond(&mut stream, "403 Forbidden", "Invalid path");
        return;
    }
    let relative = if decoded == "/" {
        "index.html"
    } else {
        decoded.trim_start_matches('/')
    };
    let Ok(path) = root.join(relative).canonicalize() else {
        respond(&mut stream, "404 Not Found", "Not found");
        return;
    };
    if !path.starts_with(root) || !path.is_file() {
        respond(&mut stream, "403 Forbidden", "Not a report file");
        return;
    }
    let mime = match path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or_default()
    {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "md" | "tsv" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    let Ok(mut file) = File::open(path) else {
        respond(&mut stream, "404 Not Found", "Not found");
        return;
    };
    let Ok(meta) = file.metadata() else {
        return;
    };
    if write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", meta.len()).is_err() { return; }
    if method == "GET" {
        let _ = std::io::copy(&mut file, &mut stream);
    }
}

fn main() -> std::io::Result<()> {
    let root = PathBuf::from(
        env::args()
            .nth(1)
            .unwrap_or_else(|| "reports/decode-n".into()),
    )
    .canonicalize()?;
    let port = env::args().nth(2).unwrap_or_else(|| "8769".into());
    let listener = TcpListener::bind(format!("127.0.0.1:{port}"))?;
    println!("VVF dN report: http://127.0.0.1:{port}/");
    for stream in listener.incoming() {
        let root = root.clone();
        if let Ok(stream) = stream {
            std::thread::spawn(move || handle(stream, &root));
        }
    }
    Ok(())
}
