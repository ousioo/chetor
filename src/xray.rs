use std::{
    fs, io,
    path::Path,
    process::{Command, Stdio},
};
pub fn set_strategy(path: &Path, strategy: &str) -> io::Result<()> {
    if strategy != "leastPing" && strategy != "leastLoad" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported Xray strategy",
        ));
    }
    let mut text = fs::read_to_string(path)?;
    let mut from = 0usize;
    let mut count = 0usize;
    while let Some(rel) = text[from..].find("\"strategy\"") {
        let key = from + rel;
        let colon = key + "\"strategy\"".len();
        let open = text[colon..].find('{').map(|x| colon + x).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Xray strategy object missing")
        })?;
        let mut depth = 0i32;
        let mut quoted = false;
        let mut escape = false;
        let mut end = None;
        for (off, ch) in text[open..].char_indices() {
            if quoted {
                if escape {
                    escape = false
                } else if ch == '\\' {
                    escape = true
                } else if ch == '"' {
                    quoted = false
                }
                continue;
            }
            if ch == '"' {
                quoted = true
            } else if ch == '{' {
                depth += 1
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + off + 1);
                    break;
                }
            }
        }
        let close = end.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "unterminated Xray strategy")
        })?;
        let object = &text[open..close];
        let type_pos = object.find("\"type\"").ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Xray strategy type missing")
        })?;
        let value_start = open + type_pos + 6;
        let quote = text[value_start..]
            .find('"')
            .map(|x| value_start + x)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "Xray strategy value missing")
            })?;
        let value_end = quote
            + 1
            + text[quote + 1..].find('"').ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Xray strategy value unterminated",
                )
            })?;
        text.replace_range(quote + 1..value_end, strategy);
        count += 1;
        from = quote + 1 + strategy.len();
    }
    if count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no Xray balancer strategy found",
        ));
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)
}
pub fn enable_local_api(path: &Path) -> io::Result<()> {
    let mut text = fs::read_to_string(path)?;
    if text.contains("\"chetor-api\"") {
        return Ok(());
    }
    if text.contains("\"api\"") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "existing Xray API configuration requires manual merge",
        ));
    }
    let inbound = r#"{"tag":"chetor-api","listen":"127.0.0.1","port":10085,"protocol":"dokodemo-door","settings":{"address":"127.0.0.1"}}"#;
    insert_array(&mut text, "inbounds", inbound, false)?;
    let rule = r#"{"type":"field","inboundTag":["chetor-api"],"outboundTag":"chetor-api"}"#;
    insert_array(&mut text, "rules", rule, true)?;
    let root_open = text
        .find('{')
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Xray root object missing"))?;
    let root_close = matching(&text, root_open, '{', '}')?;
    let has_root_members = !text[root_open + 1..root_close].trim().is_empty();
    let api = r#""api":{"tag":"chetor-api","services":["HandlerService","RoutingService"]}"#;
    let addition = if has_root_members {
        format!(",{api}")
    } else {
        api.to_string()
    };
    text.insert_str(root_close, &addition);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)
}
fn insert_array(text: &mut String, key: &str, value: &str, prepend: bool) -> io::Result<()> {
    let key_at = text.find(&format!("\"{key}\"")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray {key} array missing"),
        )
    })?;
    let open = key_at
        + text[key_at..]
            .find('[')
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Xray array missing"))?;
    let close = matching(text, open, '[', ']')?;
    let nonempty = text[open + 1..close].trim().len() > 0;
    let insertion = if prepend { open + 1 } else { close };
    let addition = if prepend {
        format!("{value}{}", if nonempty { "," } else { "" })
    } else {
        format!("{}{value}", if nonempty { "," } else { "" })
    };
    text.insert_str(insertion, &addition);
    Ok(())
}
fn matching(text: &str, open: usize, left: char, right: char) -> io::Result<usize> {
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escape = false;
    for (off, ch) in text[open..].char_indices() {
        if quoted {
            if escape {
                escape = false
            } else if ch == '\\' {
                escape = true
            } else if ch == '"' {
                quoted = false
            }
            continue;
        }
        if ch == '"' {
            quoted = true
        } else if ch == left {
            depth += 1
        } else if ch == right {
            depth -= 1;
            if depth == 0 {
                return Ok(open + off);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "unterminated Xray JSON structure",
    ))
}
pub fn validate_active_pool(path: &Path) -> io::Result<()> {
    let text = fs::read_to_string(path)?;
    for port in 19060..=19063 {
        if !has_port_value(&text, port) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray config missing an active Tor outbound",
            ));
        }
    }
    if has_port_value(&text, 19064) || has_port_value(&text, 19065) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "tester SOCKS ports must not enter Xray client pool",
        ));
    }
    Ok(())
}
fn has_port_value(text: &str, port: u16) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find("\"port\"") {
        rest = &rest[index + 6..];
        let Some(colon) = rest.find(':') else {
            return false;
        };
        rest = rest[colon + 1..].trim_start();
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest[..digits].parse::<u16>().ok() == Some(port) {
            return true;
        }
        if digits > 0 {
            rest = &rest[digits..];
        }
    }
    false
}
pub fn selected_backend() -> Option<String> {
    let out = Command::new("xray")
        .args([
            "api",
            "bi",
            "--server=127.0.0.1:10085",
            "-timeout",
            "1",
            "tor-pool",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let body = String::from_utf8_lossy(&out.stdout);
    let lower = body.to_ascii_lowercase();
    let marker = lower.find("select")?;
    let tail = &lower[marker..];
    ["tor-1", "tor-2", "tor-3", "tor-4"]
        .iter()
        .find(|tag| tail.contains(**tag))
        .map(|s| s.to_string())
}
pub fn validate(path: &Path) -> bool {
    Command::new("xray")
        .args(["run", "-test", "-config"])
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn updates_only_balancer_strategy_values() {
        let p = std::env::temp_dir().join(format!("chetor-xray-{}.json", std::process::id()));
        fs::write(
            &p,
            r#"{"routing":{"balancers":[{"strategy":{"type":"leastPing"}}]}}"#,
        )
        .unwrap();
        set_strategy(&p, "leastLoad").unwrap();
        let s = fs::read_to_string(&p).unwrap();
        assert!(s.contains("leastLoad"));
        assert!(!s.contains("leastPing"));
        let _ = fs::remove_file(p);
    }
    #[test]
    fn adds_private_loopback_api_and_is_idempotent() {
        let p = std::env::temp_dir().join(format!("chetor-xray-api-{}.json", std::process::id()));
        fs::write(&p,r#"{"log":{"loglevel":"warning"},"inbounds":[{"listen":"127.0.0.1","port":21080,"protocol":"socks","settings":{"auth":"noauth"}}],"outbounds":[{"tag":"tor-1","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19060}]}}],"routing":{"rules":[]}}"#).unwrap();
        enable_local_api(&p).unwrap();
        enable_local_api(&p).unwrap();
        let t = fs::read_to_string(&p).unwrap();
        assert_eq!(t.matches("chetor-api").count(), 4);
        assert!(t.contains("127.0.0.1"));
        if std::path::Path::new("vendor/xray").exists() {
            let result = Command::new("vendor/xray")
                .args(["run", "-test", "-config"])
                .arg(&p)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(result.success());
        }
        let _ = fs::remove_file(p);
    }
    #[test]
    fn rejects_tester_port_in_client_pool() {
        let p = std::env::temp_dir().join(format!("chetor-xray-pool-{}.json", std::process::id()));
        fs::write(&p, r#"{"password":"19065","outbounds":[{"port":19060},{"port":19061},{"port":19062},{"port":19063}]}"#).unwrap();
        assert!(validate_active_pool(&p).is_ok());
        fs::write(&p, r#"{"outbounds":[{"port":19060},{"port":19061},{"port":19062},{"port":19063},{"port":19064}]}"#).unwrap();
        assert!(validate_active_pool(&p).is_err());
        fs::write(&p, r#"{"outbounds":[{"port":19060},{"port":19061},{"port":19062},{"port":19063},{"port":19065}]}"#).unwrap();
        assert!(validate_active_pool(&p).is_err());
        let _ = fs::remove_file(p);
    }
    #[test]
    fn augmented_mounted_xray_config_passes_bundled_validator_when_available() {
        let source = Path::new("config/xray.json");
        if !source.exists()
            || !Path::new("vendor/xray").exists()
            || !Path::new("/run/chetor-secrets/tls.crt").is_file()
            || !Path::new("/run/chetor-secrets/tls.key").is_file()
        {
            return;
        }
        let p =
            std::env::temp_dir().join(format!("chetor-xray-mounted-{}.json", std::process::id()));
        fs::copy(source, &p).unwrap();
        validate_active_pool(&p).unwrap();
        enable_local_api(&p).unwrap();
        let result = Command::new("vendor/xray")
            .args(["run", "-test", "-config"])
            .arg(&p)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(result.success());
        let _ = fs::remove_file(p);
    }
}
