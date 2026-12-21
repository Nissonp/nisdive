use crate::VoiceError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceEndpoint {
    pub host: String,
    pub port: u16,
    pub path: String,
    pub loopback: bool,
}

pub fn classify_voice_endpoint(url: &str) -> Result<VoiceEndpoint, VoiceError> {
    let Some(rest) = url.strip_prefix("http://") else {
        return Err(VoiceError::BadEndpoint);
    };
    if rest.is_empty() || rest.contains('@') || rest.contains('\\') || rest.contains(' ') {
        return Err(VoiceError::BadEndpoint);
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || path.contains("..") {
        return Err(VoiceError::BadEndpoint);
    }
    let (host, port_text) = split_authority(authority)?;
    if !host_chars_ok(&host) {
        return Err(VoiceError::BadEndpoint);
    }
    let port = if let Some(text) = port_text {
        text.parse::<u16>().map_err(|_| VoiceError::BadEndpoint)?
    } else {
        80
    };
    if port == 0 {
        return Err(VoiceError::BadEndpoint);
    }
    Ok(VoiceEndpoint {
        loopback: host_is_loopback(&host),
        host,
        port,
        path,
    })
}

fn split_authority(authority: &str) -> Result<(String, Option<&str>), VoiceError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']').ok_or(VoiceError::BadEndpoint)?;
        let host = rest[..end].to_string();
        let after = &rest[end + 1..];
        if after.is_empty() {
            return Ok((host, None));
        }
        let port = after.strip_prefix(':').ok_or(VoiceError::BadEndpoint)?;
        return Ok((host, Some(port)));
    }
    if authority.matches(':').count() > 1 {
        return Err(VoiceError::BadEndpoint);
    }
    match authority.split_once(':') {
        Some((host, port)) => Ok((host.to_string(), Some(port))),
        None => Ok((authority.to_string(), None)),
    }
}

fn host_chars_ok(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':'))
}

fn host_is_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host == "::1" {
        return true;
    }
    let mut parts = host.split('.');
    let Some(first) = parts.next().and_then(|part| part.parse::<u8>().ok()) else {
        return false;
    };
    let rest = parts.collect::<Vec<_>>();
    first == 127 && rest.len() == 3 && rest.iter().all(|part| part.parse::<u8>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::classify_voice_endpoint;
    use crate::VoiceError;

    #[test]
    fn loopback_is_accepted_and_lookalikes_are_not() {
        let local = classify_voice_endpoint("http://127.0.0.1:8080/inference").unwrap();
        assert!(local.loopback);
        assert_eq!(local.port, 8080);
        assert!(
            classify_voice_endpoint("http://localhost:5000")
                .unwrap()
                .loopback
        );
        assert!(
            classify_voice_endpoint("http://[::1]:8080")
                .unwrap()
                .loopback
        );
        let cloud = classify_voice_endpoint("http://api.openai.com/v1").unwrap();
        assert!(!cloud.loopback);
        assert!(
            !classify_voice_endpoint("http://127.0.0.1.evil.example")
                .unwrap()
                .loopback
        );
        assert_eq!(
            classify_voice_endpoint("https://127.0.0.1:8080").unwrap_err(),
            VoiceError::BadEndpoint
        );
        assert!(classify_voice_endpoint("http://user:pass@127.0.0.1").is_err());
    }
}
