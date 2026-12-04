use std::net::Ipv6Addr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DestinationOutcome {
    Reachable,
    HttpForbidden,
    HttpError,
    ConnectionError,
}

impl DestinationOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reachable => "reachable",
            Self::HttpForbidden => "http_403",
            Self::HttpError => "http_error",
            Self::ConnectionError => "connection_error",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "reachable" => Self::Reachable,
            "http_403" => Self::HttpForbidden,
            "http_error" => Self::HttpError,
            "connection_error" => Self::ConnectionError,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DestinationResult {
    pub url: String,
    pub outcome: DestinationOutcome,
    pub status_code: Option<u16>,
    pub latency_ms: Option<u64>,
    pub observed_at: u64,
}

pub fn classify_http_status(status: Option<u16>) -> DestinationOutcome {
    match status {
        Some(200..=399) => DestinationOutcome::Reachable,
        Some(403) => DestinationOutcome::HttpForbidden,
        Some(100..=599) => DestinationOutcome::HttpError,
        _ => DestinationOutcome::ConnectionError,
    }
}

pub fn parse_destinations(value: &str) -> Result<Vec<String>, String> {
    if value.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut destinations = Vec::new();
    for raw in value.split(',') {
        let url = raw.trim();
        if url.is_empty() || url.len() > 2048 || !url.is_ascii() {
            return Err(
                "bridge compatibility destinations must be non-empty ASCII URLs under 2048 bytes"
                    .into(),
            );
        }
        let (scheme, rest) = if let Some(rest) = url.strip_prefix("https://") {
            ("https", rest)
        } else if let Some(rest) = url.strip_prefix("http://") {
            ("http", rest)
        } else {
            return Err("bridge compatibility destinations must use HTTP or HTTPS".into());
        };
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let path = &rest[authority_end..];
        if authority.is_empty()
            || authority.contains('@')
            || authority.contains(['?', '#', '\\', '"', '\'', ' '])
            || path.contains(['?', '#', '\\', '"', '\'', ' '])
            || path.bytes().any(|byte| byte < 0x21 || byte == 0x7f)
        {
            return Err("bridge compatibility URLs cannot contain credentials, query strings, fragments, or whitespace".into());
        }
        let (host, port) = parse_authority(authority)?;
        if !valid_host(host) || port.is_some_and(|port| port == 0) {
            return Err("bridge compatibility URL has an invalid host or port".into());
        }
        let normalized = format!("{scheme}://{}{}", authority.to_ascii_lowercase(), path);
        if destinations.contains(&normalized) {
            return Err("bridge compatibility destinations must be unique".into());
        }
        destinations.push(normalized);
    }
    if destinations.len() > 8 {
        return Err("bridge compatibility destinations allow at most 8 URLs".into());
    }
    Ok(destinations)
}

fn parse_authority(authority: &str) -> Result<(&str, Option<u16>), String> {
    if let Some(bracketed) = authority.strip_prefix('[') {
        let close = bracketed
            .find(']')
            .ok_or_else(|| "invalid bracketed IPv6 destination".to_string())?;
        let host = &bracketed[..close];
        host.parse::<Ipv6Addr>()
            .map_err(|_| "invalid bracketed IPv6 destination".to_string())?;
        let suffix = &bracketed[close + 1..];
        let port = if suffix.is_empty() {
            None
        } else {
            Some(parse_port(suffix.strip_prefix(':').ok_or_else(|| {
                "invalid bridge compatibility destination port".to_string()
            })?)?)
        };
        return Ok((host, port));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(parse_port(port)?)),
        None => (authority, None),
    };
    Ok((host, port))
}

fn parse_port(value: &str) -> Result<u16, String> {
    let port = value
        .parse::<u16>()
        .map_err(|_| "invalid bridge compatibility destination port".to_string())?;
    if port == 0 {
        return Err("invalid bridge compatibility destination port".into());
    }
    Ok(port)
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':'))
        && !host.starts_with('.')
        && !host.ends_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_http_forbidden_is_not_connection_failure() {
        assert_eq!(
            classify_http_status(Some(200)),
            DestinationOutcome::Reachable
        );
        assert_eq!(
            classify_http_status(Some(403)),
            DestinationOutcome::HttpForbidden
        );
        assert_eq!(
            classify_http_status(Some(503)),
            DestinationOutcome::HttpError
        );
        assert_eq!(
            classify_http_status(None),
            DestinationOutcome::ConnectionError
        );
    }

    #[test]
    fn parses_safe_configured_http_destinations() {
        assert_eq!(
            parse_destinations("https://example.net/check, http://[2001:db8::1]:8080/path")
                .unwrap(),
            vec![
                "https://example.net/check",
                "http://[2001:db8::1]:8080/path"
            ]
        );
        for invalid in [
            "ftp://example.net/",
            "https://user:pass@example.net/",
            "https://example.net/?token=value",
            "https://example.net/#fragment",
            "https://example.net/,https://example.net/",
            "https://example.net:0/",
        ] {
            assert!(parse_destinations(invalid).is_err(), "accepted {invalid}");
        }
    }
}
