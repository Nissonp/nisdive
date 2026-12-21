use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::endpoint::{classify_voice_endpoint, VoiceEndpoint};
use crate::VoiceError;

#[derive(Debug, Clone)]
pub struct LoopbackClient {
    pub local_only: bool,
}

impl Default for LoopbackClient {
    fn default() -> Self {
        Self { local_only: true }
    }
}

impl LoopbackClient {
    pub fn post(
        &self,
        url: &str,
        path: &str,
        body: &[u8],
        content_type: &str,
    ) -> Result<Vec<u8>, VoiceError> {
        let endpoint = classify_voice_endpoint(url)?;
        if self.local_only && !endpoint.loopback {
            return Err(VoiceError::EgressBlocked);
        }
        if !literal_loopback(&endpoint.host) {
            return Err(VoiceError::EgressBlocked);
        }
        let request = encode(&endpoint, path, body, content_type);
        let address = if endpoint.host == "::1" {
            format!("[::1]:{}", endpoint.port)
        } else if endpoint.host.eq_ignore_ascii_case("localhost") {
            format!("127.0.0.1:{}", endpoint.port)
        } else {
            format!("{}:{}", endpoint.host, endpoint.port)
        };
        let mut stream = TcpStream::connect(address).map_err(|_| VoiceError::Transport)?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
        stream
            .write_all(&request)
            .map_err(|_| VoiceError::Transport)?;
        read_http(&mut stream)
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

fn encode(endpoint: &VoiceEndpoint, path: &str, body: &[u8], content_type: &str) -> Vec<u8> {
    let target = join_path(&endpoint.path, path);
    let host = format!("{}:{}", endpoint.host, endpoint.port);
    let header = format!(
        "POST {target} HTTP/1.1\r\nHost: {host}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nAccept: application/json\r\n\r\n",
        body.len()
    );
    let mut bytes = header.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

fn join_path(base: &str, suffix: &str) -> String {
    if suffix.starts_with('/') && base == "/" {
        return suffix.to_string();
    }
    let base = base.trim_end_matches('/');
    if suffix.is_empty() {
        if base.is_empty() {
            "/".into()
        } else {
            base.to_string()
        }
    } else if suffix.starts_with('/') {
        format!("{base}{suffix}")
    } else {
        format!("{base}/{suffix}")
    }
}

fn read_http(reader: &mut impl Read) -> Result<Vec<u8>, VoiceError> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        // Spoken replies from a neural voice are 16-bit WAV and can exceed 1 MB.
        if buf.len() > 16_777_216 {
            return Err(VoiceError::Transport);
        }
        match reader.read(&mut tmp) {
            Ok(0) => break,
            Ok(count) => buf.extend_from_slice(&tmp[..count]),
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut =>
            {
                if buf.is_empty() {
                    return Err(VoiceError::Transport);
                }
                break;
            }
            Err(_) => {
                if buf.is_empty() {
                    return Err(VoiceError::Transport);
                }
                break;
            }
        }
    }
    let split = buf
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or(VoiceError::Transport)?;
    let header = std::str::from_utf8(&buf[..split]).map_err(|_| VoiceError::Transport)?;
    let status = header
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or(VoiceError::Transport)?;
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(VoiceError::RedirectBlocked);
    }
    if !(200..300).contains(&status) {
        return Err(VoiceError::Transport);
    }
    Ok(buf[split + 4..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::LoopbackClient;
    use crate::VoiceError;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn public_hosts_and_redirects_are_refused() {
        let err = LoopbackClient::default()
            .post(
                "http://api.openai.com/v1",
                "/audio/speech",
                b"{}",
                "application/json",
            )
            .unwrap_err();
        assert_eq!(err, VoiceError::EgressBlocked);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://api.openai.com/v1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        });
        let err = LoopbackClient::default()
            .post(
                &format!("http://127.0.0.1:{port}"),
                "/inference",
                b"audio",
                "application/octet-stream",
            )
            .unwrap_err();
        assert_eq!(err, VoiceError::RedirectBlocked);
    }
}
