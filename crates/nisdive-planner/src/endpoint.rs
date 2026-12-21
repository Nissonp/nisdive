use crate::PlanError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub loopback: bool,
}

pub fn classify_endpoint(url: &str) -> Result<Endpoint, PlanError> {
    let (scheme, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (Scheme::Https, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (Scheme::Http, rest)
    } else {
        return Err(PlanError::BadEndpoint);
    };
    if rest.is_empty() || rest.contains('@') || rest.contains('\\') || rest.contains(' ') {
        return Err(PlanError::BadEndpoint);
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || path.contains("..") {
        return Err(PlanError::BadEndpoint);
    }
    let (host, port_text) = split_authority(authority)?;
    if !host_chars_ok(&host) {
        return Err(PlanError::BadEndpoint);
    }
    let port = if let Some(text) = port_text {
        text.parse::<u16>().map_err(|_| PlanError::BadEndpoint)?
    } else {
        match scheme {
            Scheme::Http => 80,
            Scheme::Https => 443,
        }
    };
    if port == 0 {
        return Err(PlanError::BadEndpoint);
    }
    Ok(Endpoint {
        scheme,
        loopback: host_is_loopback(&host),
        host,
        port,
        path,
    })
}

fn split_authority(authority: &str) -> Result<(String, Option<&str>), PlanError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']').ok_or(PlanError::BadEndpoint)?;
        let host = rest[..end].to_string();
        let after = &rest[end + 1..];
        if after.is_empty() {
            return Ok((host, None));
        }
        let port = after.strip_prefix(':').ok_or(PlanError::BadEndpoint)?;
        return Ok((host, Some(port)));
    }
    if authority.matches(':').count() > 1 {
        return Err(PlanError::BadEndpoint);
    }
    match authority.split_once(':') {
        Some((host, port)) => Ok((host.to_string(), Some(port))),
        None => Ok((authority.to_string(), None)),
    }
}

fn host_chars_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == ':')
}

fn host_is_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host == "::1" {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    let octets: Option<Vec<u8>> = parts.iter().map(|part| part.parse::<u8>().ok()).collect();
    matches!(octets, Some(values) if values[0] == 127)
}

#[cfg(test)]
mod tests {
    use super::classify_endpoint;

    #[test]
    fn loopback_and_lookalikes() {
        let local = classify_endpoint("http://127.0.0.1:11434/v1").unwrap();
        assert!(local.loopback);
        assert_eq!(local.port, 11434);
        assert_eq!(local.path, "/v1");
        assert!(classify_endpoint("http://localhost/v1").unwrap().loopback);
        assert!(classify_endpoint("http://[::1]:8080/").unwrap().loopback);
        assert!(!classify_endpoint("https://api.openai.com/v1").unwrap().loopback);
        assert!(!classify_endpoint("http://127.0.0.1.evil.example/v1")
            .unwrap()
            .loopback);
        assert!(classify_endpoint("http://user@127.0.0.1/").is_err());
        assert!(classify_endpoint("ftp://127.0.0.1/").is_err());
    }
}
