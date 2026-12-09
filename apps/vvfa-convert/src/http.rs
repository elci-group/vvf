// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Minimal HTTP/1.1: one request per connection, `Content-Length` bodies only.
use std::io::{BufRead, BufReader, Read, Write};

pub const MAX_HEAD_BYTES: usize = 16 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub content_length: Option<u64>,
    pub chunked: bool,
}

impl Request {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum HeadError {
    Closed,
    TooLarge,
    Malformed,
}

/// Percent-decode a query component (`+` is a space). Invalid escapes are kept literally.
pub fn decode(s: &str) -> String {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (
            b[i],
            b.get(i + 1).copied().and_then(hex),
            b.get(i + 2).copied().and_then(hex),
        ) {
            (b'+', ..) => out.push(b' '),
            (b'%', Some(hi), Some(lo)) => {
                out.push(hi << 4 | lo);
                i += 2;
            }
            (c, ..) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read the request line and headers, leaving the body unread in `reader`.
pub fn read_head<R: Read>(reader: &mut BufReader<R>) -> Result<Request, HeadError> {
    let mut total = 0usize;
    let mut line = String::new();
    let mut next = |line: &mut String| -> Result<usize, HeadError> {
        line.clear();
        let n = reader
            .by_ref()
            .take((MAX_HEAD_BYTES - total + 1) as u64)
            .read_line(line)
            .map_err(|_| HeadError::Malformed)?;
        total += n;
        if total > MAX_HEAD_BYTES {
            return Err(HeadError::TooLarge);
        }
        Ok(n)
    };
    if next(&mut line)? == 0 {
        return Err(HeadError::Closed);
    }
    let mut parts = line.trim_end().split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(HeadError::Malformed);
    };
    if !version.starts_with("HTTP/1.") || method.is_empty() {
        return Err(HeadError::Malformed);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect();
    let mut request = Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query,
        content_length: None,
        chunked: false,
    };
    loop {
        if next(&mut line)? == 0 {
            return Err(HeadError::Malformed);
        }
        let header = line.trim_end();
        if header.is_empty() {
            return Ok(request);
        }
        let (name, value) = header.split_once(':').ok_or(HeadError::Malformed)?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            let length = value.parse().map_err(|_| HeadError::Malformed)?;
            if request
                .content_length
                .replace(length)
                .is_some_and(|old| old != length)
            {
                return Err(HeadError::Malformed);
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            request.chunked = true;
        }
    }
}

pub struct Response<'a> {
    pub status: u16,
    pub reason: &'a str,
    pub content_type: &'a str,
    pub headers: Vec<(String, String)>,
}

impl<'a> Response<'a> {
    pub fn new(status: u16, reason: &'a str, content_type: &'a str) -> Self {
        Self {
            status,
            reason,
            content_type,
            headers: Vec::new(),
        }
    }
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_owned(), value.into()));
        self
    }
    /// Write the status line and headers for a body of `length` bytes.
    pub fn write_head(&self, out: &mut impl Write, length: u64) -> std::io::Result<()> {
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {length}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n",
            self.status, self.reason, self.content_type
        );
        for (name, value) in &self.headers {
            // Values are produced by this service; strip line breaks defensively.
            head.push_str(&format!("{name}: {}\r\n", value.replace(['\r', '\n'], " ")));
        }
        head.push_str("\r\n");
        out.write_all(head.as_bytes())
    }
    pub fn send(&self, out: &mut impl Write, body: &[u8]) -> std::io::Result<()> {
        self.write_head(out, body.len() as u64)?;
        out.write_all(body)?;
        out.flush()
    }
}

/// A download name derived from an uploaded file name: safe characters only, `.vvfa` extension.
pub fn output_name(upload: Option<&str>) -> String {
    let base = upload
        .and_then(|n| n.rsplit(['/', '\\']).next())
        .map(|n| n.rsplit_once('.').map_or(n, |(stem, _)| stem))
        .unwrap_or("audio");
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        .take(96)
        .collect();
    let clean = clean.trim_matches(['.', ' ']);
    format!("{}.vvfa", if clean.is_empty() { "audio" } else { clean })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Result<Request, HeadError> {
        read_head(&mut BufReader::new(text.as_bytes()))
    }

    #[test]
    fn parses_a_post() {
        let r = head("POST /convert?profile=archival&name=My%20Song.flac HTTP/1.1\r\nHost: x\r\nContent-Length: 42\r\n\r\nbody").unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.path, "/convert");
        assert_eq!(r.param("profile"), Some("archival"));
        assert_eq!(r.param("name"), Some("My Song.flac"));
        assert_eq!(r.content_length, Some(42));
    }

    #[test]
    fn rejects_bad_heads() {
        assert_eq!(head(""), Err(HeadError::Closed));
        assert_eq!(head("GET /\r\n\r\n"), Err(HeadError::Malformed));
        assert_eq!(
            head("GET / HTTP/1.1\r\nContent-Length: x\r\n\r\n"),
            Err(HeadError::Malformed)
        );
        assert_eq!(
            head("GET / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n"),
            Err(HeadError::Malformed)
        );
        assert_eq!(
            head("GET / HTTP/1.1\r\nHost: x\r\n"),
            Err(HeadError::Malformed)
        );
        let big = format!(
            "GET / HTTP/1.1\r\nX: {}\r\n\r\n",
            "a".repeat(MAX_HEAD_BYTES)
        );
        assert_eq!(head(&big), Err(HeadError::TooLarge));
        assert!(
            head("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n")
                .unwrap()
                .chunked
        );
    }

    #[test]
    fn decodes_queries() {
        assert_eq!(decode("a%2Fb+c"), "a/b c");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz"), "%zz");
        assert_eq!(decode("%é1"), "%é1");
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(output_name(Some("Track 01.flac")), "Track 01.vvfa");
        assert_eq!(output_name(Some("../../etc/passwd")), "passwd.vvfa");
        assert_eq!(output_name(Some("C:\\music\\a\"b;c.wav")), "abc.vvfa");
        assert_eq!(output_name(Some("\r\n.flac")), "audio.vvfa");
        assert_eq!(output_name(None), "audio.vvfa");
    }
}
