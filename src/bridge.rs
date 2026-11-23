use std::{collections::HashSet, fs, io, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bridge {
    pub line: String,
    pub transport: String,
    pub endpoint_host: String,
    pub endpoint_port: u16,
    pub webtunnel_host: Option<String>,
    pub transport_mode: Option<String>,
    pub enabled: bool,
    pub priority: i32,
}
impl Bridge {
    pub fn parse(input: &str) -> Result<Self, String> {
        let raw = input.trim();
        if raw.is_empty() || raw.starts_with('#') {
            return Err("empty".into());
        }
        let raw = raw
            .strip_prefix("Bridge ")
            .or_else(|| raw.strip_prefix("bridge "))
            .unwrap_or(raw)
            .trim();
        let mut p = raw.split_whitespace();
        let transport = p.next().unwrap_or("").to_ascii_lowercase();
        if transport != "obfs4" && transport != "webtunnel" {
            return Err("unsupported bridge transport".into());
        }
        let endpoint = p.next().ok_or("missing endpoint")?;
        let (endpoint_host, endpoint_port) = parse_endpoint(endpoint)?;
        let mut params = p.map(canonical_param).collect::<Vec<_>>();
        if params.is_empty() {
            return Err("missing bridge transport parameters".into());
        }
        if transport == "obfs4" && !params.iter().any(|v| v.starts_with("cert=")) {
            return Err("obfs4 bridge requires cert".into());
        }
        let webtunnel_url = params.iter().find_map(|v| v.strip_prefix("url="));
        if transport == "webtunnel" && webtunnel_url.is_none() {
            return Err("webtunnel bridge requires url".into());
        }
        let (webtunnel_host, url_mode) = if let Some(url) = webtunnel_url {
            let (host, mode) = parse_url_host(url).ok_or("invalid webtunnel url")?;
            (Some(host), Some(mode))
        } else {
            (None, None)
        };
        let explicit_mode = params
            .iter()
            .find_map(|v| {
                v.strip_prefix("mode=")
                    .or_else(|| v.strip_prefix("protocol="))
            })
            .map(str::to_ascii_lowercase);
        params.sort_by(|a, b| {
            let (ak, av) = split_param(a);
            let (bk, bv) = split_param(b);
            ak.cmp(bk).then_with(|| av.cmp(bv))
        });
        let canonical_endpoint = format_endpoint(&endpoint_host, endpoint_port);
        let line = format!(
            "Bridge {transport} {canonical_endpoint} {}",
            params.join(" ")
        );
        Ok(Self {
            line,
            transport,
            endpoint_host,
            endpoint_port,
            webtunnel_host,
            transport_mode: explicit_mode.or(url_mode),
            enabled: true,
            priority: 0,
        })
    }
    pub fn safe_id(&self) -> String {
        let mut h = 0xcbf29ce484222325u64;
        for b in self.line.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("{}:{h:016x}", self.transport)
    }
    pub fn short_id(&self) -> String {
        let id = self.safe_id();
        let suffix = id.rsplit(':').next().unwrap_or(&id);
        format!("{}:{}", self.transport, &suffix[..8.min(suffix.len())])
    }
}
fn split_param(s: &str) -> (&str, &str) {
    s.split_once('=').unwrap_or((s, ""))
}
fn canonical_param(param: &str) -> String {
    let Some(url) = param.strip_prefix("url=") else {
        return param.to_string();
    };
    let Some((scheme, tail)) = url.split_once("://") else {
        return param.to_string();
    };
    let authority_end = tail.find(['/', '?', '#']).unwrap_or(tail.len());
    let (authority, suffix) = tail.split_at(authority_end);
    let (user, host_port) = authority
        .rsplit_once('@')
        .map_or((None, authority), |(u, h)| (Some(u), h));
    let canonical_host =
        if let Some((host, port)) = host_port.strip_prefix('[').and_then(|v| v.split_once(']')) {
            format!("[{}]{}", host.to_ascii_lowercase(), port)
        } else if let Some((host, port)) = host_port.rsplit_once(':') {
            if port.bytes().all(|b| b.is_ascii_digit()) {
                format!("{}:{port}", host.to_ascii_lowercase())
            } else {
                host_port.to_ascii_lowercase()
            }
        } else {
            host_port.to_ascii_lowercase()
        };
    let authority = user.map_or(canonical_host.clone(), |u| format!("{u}@{canonical_host}"));
    format!(
        "url={}://{}{}",
        scheme.to_ascii_lowercase(),
        authority,
        suffix
    )
}
fn parse_endpoint(input: &str) -> Result<(String, u16), String> {
    let (host, port) = if let Some(rest) = input.strip_prefix('[') {
        let (host, suffix) = rest.split_once(']').ok_or("invalid IPv6 endpoint")?;
        let port = suffix.strip_prefix(':').ok_or("missing endpoint port")?;
        (host, port)
    } else {
        input.rsplit_once(':').ok_or("missing host and port")?
    };
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or("invalid endpoint port")?;
    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return Err("invalid endpoint host".into());
    }
    Ok((host.to_ascii_lowercase(), port))
}
fn format_endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}
fn parse_url_host(url: &str) -> Option<(String, String)> {
    let (scheme, tail) = url.split_once("://")?;
    let authority = tail
        .split('/')
        .next()?
        .split('?')
        .next()?
        .split('#')
        .next()?;
    let authority = authority.rsplit('@').next()?;
    let host = if authority.starts_with('[') {
        authority.split_once(']')?.0.strip_prefix('[')?
    } else {
        authority.split(':').next()?
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_ascii_lowercase(), scheme.to_ascii_lowercase()))
}
pub fn load(path: &Path) -> io::Result<Vec<Bridge>> {
    let text = fs::read_to_string(path)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if let Ok(b) = Bridge::parse(line) {
            if seen.insert(b.safe_id()) {
                out.push(b);
            }
        }
    }
    Ok(out)
}
pub fn save(path: &Path, bridges: &[Bridge]) -> io::Result<()> {
    let tmp = path.with_extension("txt.tmp");
    let text = bridges
        .iter()
        .map(|b| b.line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_prefix_whitespace_and_parameter_order() {
        let a = Bridge::parse(" obfs4 relay.example:443 iat-mode=0 cert=fixture ").unwrap();
        let b = Bridge::parse("Bridge obfs4 RELAY.example:443 cert=fixture   iat-mode=0").unwrap();
        assert_eq!(a.line, b.line);
        assert_eq!(a.safe_id(), b.safe_id());
    }
    #[test]
    fn parses_transport_endpoints_without_exposing_secrets() {
        let o = Bridge::parse("obfs4 relay.example:443 cert=private iat-mode=0").unwrap();
        assert_eq!(
            (o.endpoint_host.as_str(), o.endpoint_port),
            ("relay.example", 443)
        );
        assert!(!o.short_id().contains("private"));
        let w = Bridge::parse(
            "webtunnel 192.0.2.3:443 url=https://Tunnel.Example:8443/secret/path mode=websocket",
        )
        .unwrap();
        assert_eq!(w.webtunnel_host.as_deref(), Some("tunnel.example"));
        assert_eq!(w.transport_mode.as_deref(), Some("websocket"));
        assert!(w.line.contains("secret/path"));
        let equivalent = Bridge::parse(
            "webtunnel 192.0.2.3:443 mode=websocket url=https://tunnel.example:8443/secret/path",
        )
        .unwrap();
        assert_eq!(w.safe_id(), equivalent.safe_id());
    }
    #[test]
    fn rejects_unknown_transports_and_invalid_endpoints() {
        assert_eq!(
            Bridge::parse("snowflake host:443").unwrap_err(),
            "unsupported bridge transport"
        );
        assert!(Bridge::parse("obfs4 [2001:db8::1]:443 cert=x").is_ok());
        assert!(Bridge::parse("obfs4 host:bad cert=x").is_err());
    }
    #[test]
    fn inventory_deduplicates_canonical_ids() {
        let p = std::env::temp_dir().join(format!("chetor-bridges-{}.txt", std::process::id()));
        fs::write(&p, "obfs4 same.example:443 cert=fixture iat-mode=0\nBridge obfs4 SAME.example:443 iat-mode=0 cert=fixture\n").unwrap();
        assert_eq!(load(&p).unwrap().len(), 1);
        let _ = fs::remove_file(p);
    }
}
#[cfg(test)]
mod dev_inventory_diagnostics {
    use super::*;

    #[test]
    fn diagnose_development_bridges() {
        let Ok(path) = std::env::var("CHETOR_TEST_BRIDGES") else {
            return;
        };

        let contents = std::fs::read_to_string(path).unwrap();
        let mut accepted = std::collections::HashSet::new();

        for (index, line) in contents.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }

            match Bridge::parse(line) {
                Ok(bridge) => {
                    if !accepted.insert(bridge.safe_id()) {
                        println!("Line {}: duplicate bridge", index + 1);
                    }
                }
                Err(reason) => {
                    println!("Line {}: rejected — {}", index + 1, reason);
                }
            }
        }

        println!("Eligible unique bridges: {}", accepted.len());

        assert!(
            accepted.len() >= 4,
            "development inventory requires four eligible bridges"
        );
    }
}
