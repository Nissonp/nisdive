use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use rustls::{ClientConfig, ClientConnection, OwnedTrustAnchor, RootCertStore, ServerName};

use crate::endpoint::{Endpoint, Scheme};
use crate::{ModelTransport, PlanError};

#[derive(Debug, Clone)]
pub struct SocketTransport {
    /// When false, a non-loopback endpoint is refused before a socket opens.
    pub allow_public: bool,
}

impl Default for SocketTransport {
    fn default() -> Self {
        Self {
            allow_public: false,
        }
    }
}

impl ModelTransport for SocketTransport {
    fn complete(
        &mut self,
        endpoint: &Endpoint,
        path: &str,
        body: &str,
        headers: &[(&str, String)],
    ) -> Result<String, PlanError> {
        if !endpoint.loopback && !self.allow_public {
            return Err(PlanError::EgressBlocked);
        }
        if endpoint.loopback && !literal_loopback(&endpoint.host) {
            return Err(PlanError::EgressBlocked);
        }
        let request = encode_request(endpoint, path, body, headers);
        let mut stream = connect(endpoint)?;
        match endpoint.scheme {
            Scheme::Http => {
                stream
                    .write_all(&request)
                    .map_err(|_| PlanError::Transport)?;
                read_http(&mut stream)
            }
            Scheme::Https => https_exchange(endpoint, &mut stream, &request),
        }
    }
}

fn literal_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "::1"
        || host
            .split('.')
            .map(|part| part.parse::<u8>().ok())
            .collect::<Option<Vec<_>>>()
            .is_some_and(|octets| octets.len() == 4 && octets[0] == 127)
}

fn connect(endpoint: &Endpoint) -> Result<TcpStream, PlanError> {
    let address = if endpoint.host == "::1" {
        format!("[::1]:{}", endpoint.port)
    } else if endpoint.host.eq_ignore_ascii_case("localhost") {
        format!("127.0.0.1:{}", endpoint.port)
    } else {
        format!("{}:{}", endpoint.host, endpoint.port)
    };
    let stream = TcpStream::connect(address).map_err(|_| PlanError::Transport)?;
    // Local CPU models can take well over 8 s to answer a screen-sized prompt.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
    Ok(stream)
}

fn encode_request(endpoint: &Endpoint, path: &str, body: &str, headers: &[(&str, String)]) -> Vec<u8> {
    let host = if endpoint.host == "::1" {
        format!("[::1]:{}", endpoint.port)
    } else {
        format!("{}:{}", endpoint.host, endpoint.port)
    };
    let mut text = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nAccept: application/json\r\n",
        body.len()
    );
    for (name, value) in headers {
        if header_ok(name, value) {
            text.push_str(name);
            text.push_str(": ");
            text.push_str(value);
            text.push_str("\r\n");
        }
    }
    text.push_str("\r\n");
    let mut bytes = text.into_bytes();
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

fn header_ok(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        && !value.contains('\r')
        && !value.contains('\n')
}

fn https_exchange(endpoint: &Endpoint, stream: &mut TcpStream, request: &[u8]) -> Result<String, PlanError> {
    let config = tls_config()?;
    let name = ServerName::try_from(endpoint.host.as_str()).map_err(|_| PlanError::Tls)?;
    let mut connection = ClientConnection::new(config, name).map_err(|_| PlanError::Tls)?;
    let mut tls = rustls::Stream::new(&mut connection, stream);
    tls.write_all(request).map_err(|_| PlanError::Tls)?;
    read_http(&mut tls)
}

fn tls_config() -> Result<Arc<ClientConfig>, PlanError> {
    let mut roots = RootCertStore::empty();
    roots.add_trust_anchors(webpki_roots::TLS_SERVER_ROOTS.iter().map(|anchor| {
        OwnedTrustAnchor::from_subject_spki_name_constraints(
            anchor.subject,
            anchor.spki,
            anchor.name_constraints,
        )
    }));
    Ok(Arc::new(
        ClientConfig::builder()
            .with_safe_defaults()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

fn read_http(reader: &mut impl Read) -> Result<String, PlanError> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        if buf.len() > 1_048_576 {
            return Err(PlanError::Transport);
        }
        match reader.read(&mut tmp) {
            Ok(0) => break,
            Ok(count) => buf.extend_from_slice(&tmp[..count]),
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut =>
            {
                if buf.is_empty() {
                    return Err(PlanError::Transport);
                }
                break;
            }
            Err(_) => {
                if buf.is_empty() {
                    return Err(PlanError::Transport);
                }
                break;
            }
        }
    }
    parse_response(&buf)
}

fn parse_response(bytes: &[u8]) -> Result<String, PlanError> {
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or(PlanError::Transport)?;
    let header = std::str::from_utf8(&bytes[..split]).map_err(|_| PlanError::Transport)?;
    let mut body = bytes[split + 4..].to_vec();
    let status = header
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or(PlanError::Transport)?;
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(PlanError::RedirectBlocked);
    }
    if !(200..300).contains(&status) {
        return Err(PlanError::Transport);
    }
    let chunked = header.to_ascii_lowercase().contains("transfer-encoding: chunked");
    if chunked {
        body = decode_chunked(&body)?;
    }
    String::from_utf8(body).map_err(|_| PlanError::Transport)
}

fn decode_chunked(mut rest: &[u8]) -> Result<Vec<u8>, PlanError> {
    let mut out = Vec::new();
    loop {
        let line_end = rest
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or(PlanError::Transport)?;
        let size_text = std::str::from_utf8(&rest[..line_end]).map_err(|_| PlanError::Transport)?;
        let size = usize::from_str_radix(
            size_text.trim().split(';').next().unwrap_or(""),
            16,
        )
        .map_err(|_| PlanError::Transport)?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            break;
        }
        if rest.len() < size + 2 {
            return Err(PlanError::Transport);
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
        if out.len() > 1_048_576 {
            return Err(PlanError::Transport);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::SocketTransport;
    use crate::endpoint::classify_endpoint;
    use crate::{ModelTransport, PlanError};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn public_endpoint_is_blocked_before_connect_and_redirects_are_not_followed() {
        let endpoint = classify_endpoint("https://api.openai.com/v1").unwrap();
        let err = SocketTransport::default()
            .complete(&endpoint, "/v1/chat/completions", "{}", &[])
            .unwrap_err();
        assert_eq!(err, PlanError::EgressBlocked);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: https://api.openai.com/v1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        });
        let endpoint = classify_endpoint(&format!("http://127.0.0.1:{port}/v1")).unwrap();
        let err = SocketTransport::default()
            .complete(&endpoint, "/v1/chat/completions", "{}", &[])
            .unwrap_err();
        assert_eq!(err, PlanError::RedirectBlocked);
    }
}
