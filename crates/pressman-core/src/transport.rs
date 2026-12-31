//! HTTP to a CUPS server, over its domain socket or TCP. One connection per request.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// Where a request waits this long for the server, it gives up, unless it asks for longer.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(20);
/// Answers above this size are refused.
pub const MAX_BODY: u64 = 64 * 1024 * 1024;
const SYSTEM_SOCKET: &str = "/run/cups/cups.sock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Server {
    Socket(PathBuf),
    /// Host and port.
    Tcp(String, u16),
}

impl std::fmt::Display for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Server::Socket(path) => write!(f, "{}", path.display()),
            Server::Tcp(host, port) if host.contains(':') => write!(f, "[{host}]:{port}"),
            Server::Tcp(host, port) => write!(f, "{host}:{port}"),
        }
    }
}

impl Server {
    /// How it is reached, without its path or name, for the log.
    pub fn reach(&self) -> &'static str {
        match self {
            Server::Socket(_) => "on a local socket",
            Server::Tcp(..) => "on the network",
        }
    }

    /// The server CUPS programs would use: `CUPS_SERVER`, else the system's socket, else port 631 here.
    pub fn from_env() -> Server {
        match std::env::var("CUPS_SERVER") {
            Ok(value) if !value.is_empty() => Server::parse(&value),
            _ if std::path::Path::new(SYSTEM_SOCKET).exists() => {
                Server::Socket(SYSTEM_SOCKET.into())
            }
            _ => Server::Tcp("localhost".into(), 631),
        }
    }

    /// Reads the forms `CUPS_SERVER` takes: a socket path, `host`, `host:port`, `[v6]:port`,
    /// each optionally followed by `/version=…`.
    pub fn parse(value: &str) -> Server {
        if value.starts_with('/') {
            let path = value.split_once("/version=").map_or(value, |(p, _)| p);
            return Server::Socket(path.into());
        }
        let value = value.split_once('/').map_or(value, |(h, _)| h);
        if let Some(rest) = value.strip_prefix('[')
            && let Some((host, after)) = rest.split_once(']')
        {
            let port = after.strip_prefix(':').and_then(|p| p.parse().ok());
            return Server::Tcp(host.into(), port.unwrap_or(631));
        }
        match value.rsplit_once(':') {
            // A second colon means a bare IPv6 address.
            Some((host, port)) if !host.contains(':') => match port.parse() {
                Ok(port) => Server::Tcp(host.into(), port),
                Err(_) => Server::Tcp(value.into(), 631),
            },
            _ => Server::Tcp(value.into(), 631),
        }
    }

    pub(crate) fn is_socket(&self) -> bool {
        matches!(self, Server::Socket(_))
    }

    /// Posts an IPP message and returns the HTTP status and the body, of `max` bytes at most,
    /// waiting up to `wait` for the server.
    pub(crate) fn post(
        &self,
        path: &str,
        peer_user: Option<&str>,
        body: &[u8],
        max: u64,
        wait: Duration,
    ) -> io::Result<(u16, Vec<u8>)> {
        let mut head = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/ipp\r\n\
             Content-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(user) = peer_user {
            head.push_str(&format!("Authorization: PeerCred {user}\r\n"));
        }
        head.push_str("\r\n");
        let mut message = head.into_bytes();
        message.extend_from_slice(body);
        match self {
            Server::Socket(path) => {
                let stream = UnixStream::connect(path)?;
                stream.set_read_timeout(Some(wait))?;
                stream.set_write_timeout(Some(TIMEOUT))?;
                exchange(stream, &message, max)
            }
            Server::Tcp(host, port) => {
                let stream = TcpStream::connect((host.as_str(), *port))?;
                stream.set_read_timeout(Some(wait))?;
                stream.set_write_timeout(Some(TIMEOUT))?;
                exchange(stream, &message, max)
            }
        }
    }
}

/// Sends an HTTP message and reads the answer, refusing a body above `max`.
pub(crate) fn exchange(
    mut stream: impl Read + Write,
    message: &[u8],
    max: u64,
) -> io::Result<(u16, Vec<u8>)> {
    // A server may answer with a refusal and close before the whole request is written.
    let sent = stream.write_all(message);
    match read_response(&mut BufReader::new(stream), max) {
        Ok(answer) => Ok(answer),
        Err(e) => Err(sent.err().unwrap_or(e)),
    }
}

fn bad(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn line(reader: &mut impl BufRead) -> io::Result<String> {
    let mut line = String::new();
    if reader.take(16 * 1024).read_line(&mut line)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn read_response(reader: &mut impl BufRead, max: u64) -> io::Result<(u16, Vec<u8>)> {
    loop {
        let status_line = line(reader)?;
        let status: u16 = status_line
            .split_ascii_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| bad("no HTTP status"))?;
        let mut length = None;
        let mut chunked = false;
        loop {
            let header = line(reader)?;
            if header.is_empty() {
                break;
            }
            let Some((name, value)) = header.split_once(':') else {
                continue;
            };
            if name.eq_ignore_ascii_case("content-length") {
                length = Some(value.trim().parse::<u64>().map_err(|_| bad("bad length"))?);
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                chunked = value.trim().eq_ignore_ascii_case("chunked");
            }
        }
        if status == 100 {
            continue;
        }
        let mut body = Vec::new();
        if chunked {
            loop {
                let size_line = line(reader)?;
                let size = size_line.split(';').next().unwrap_or("").trim();
                let size = u64::from_str_radix(size, 16).map_err(|_| bad("bad chunk size"))?;
                if size == 0 {
                    break;
                }
                if size > max - body.len() as u64 {
                    return Err(bad("answer too large"));
                }
                if reader.take(size).read_to_end(&mut body)? as u64 != size {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                line(reader)?;
            }
        } else {
            let wanted = length.unwrap_or(max);
            if wanted > max {
                return Err(bad("answer too large"));
            }
            let read = reader.take(wanted).read_to_end(&mut body)? as u64;
            if length.is_some_and(|l| l != read) {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        return Ok((status, body));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_forms() {
        let tcp = |h: &str, p| Server::Tcp(h.into(), p);
        assert_eq!(
            Server::parse("/tmp/x/cups.sock"),
            Server::Socket("/tmp/x/cups.sock".into())
        );
        assert_eq!(Server::parse("printbox"), tcp("printbox", 631));
        assert_eq!(
            Server::parse("printbox:8631/version=2.0"),
            tcp("printbox", 8631)
        );
    }

    fn read(text: &str) -> io::Result<(u16, Vec<u8>)> {
        read_response(&mut text.as_bytes(), MAX_BODY)
    }

    #[test]
    fn answers_by_length_and_in_chunks() {
        let by_length = read("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcdef").unwrap();
        assert_eq!(by_length, (200, b"abc".to_vec()));
        let chunked = read(
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
             3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(chunked, (200, b"abcde".to_vec()));
    }

    #[test]
    fn an_answer_over_the_limit_is_refused() {
        for text in [
            "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nabcd",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n",
        ] {
            assert!(read_response(&mut text.as_bytes(), 3).is_err());
            assert!(read_response(&mut text.as_bytes(), 4).is_ok());
        }
    }

    #[test]
    fn a_cut_off_answer_is_an_error() {
        assert!(read("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc").is_err());
        assert!(read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nabc").is_err());
        assert!(read("").is_err());
    }
}
