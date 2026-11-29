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

pub fn configure_default_workers(path: &Path, workers: &[(String, u16)]) -> io::Result<()> {
    let mut text = fs::read_to_string(path)?;
    let out_start = property_array(&text, "outbounds", "outbounds")?;
    let out_end = matching(&text, out_start, '[', ']')?;
    let mut objects = array_objects(&text[out_start + 1..out_end])?;
    objects.retain(|obj| !(obj.contains("\"tag\":\"tor-") || obj.contains("\"tag\": \"tor-")));
    for (id, port) in workers {
        if !matches!(*port, 20000..=20004) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid default worker SOCKS port",
            ));
        }
        objects.push(format!("{{\"tag\":\"tor-default-{id}\",\"protocol\":\"socks\",\"settings\":{{\"servers\":[{{\"address\":\"127.0.0.1\",\"port\":{port}}}]}}}}"));
    }
    text.replace_range(out_start..=out_end, &format!("[{}]", objects.join(",")));
    let balancers = text.find("\"balancers\"");
    if balancers.is_some() {
        let balancers = property_array(&text, "balancers", "routing.balancers")?;
        let end = matching(&text, balancers, '[', ']')?;
        let section = &text[balancers..=end];
        let tag_pos = section.find("\"tag\"").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray field 'routing.balancers[].tag' missing",
            )
        })?;
        let selector_pos = section[tag_pos..]
            .find("\"selector\"")
            .map(|n| tag_pos + n)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Xray field 'routing.balancers[].selector' missing",
                )
            })?;
        let open_rel = section[selector_pos..].find('[').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray field 'routing.balancers[].selector' must be an array",
            )
        })?;
        let selector_open = balancers + selector_pos + open_rel;
        let selector_close = matching(&text, selector_open, '[', ']')?;
        let selectors = workers
            .iter()
            .map(|(id, _)| format!("\"tor-default-{id}\""))
            .collect::<Vec<_>>()
            .join(",");
        text.replace_range(selector_open..=selector_close, &format!("[{selectors}]"));
    }
    let rules = property_array(&text, "rules", "routing.rules")?;
    let rules_end = matching(&text, rules, '[', ']')?;
    let section = &text[rules + 1..rules_end];
    let mut rules_objects = array_objects(section)?;
    for rule in &mut rules_objects {
        let default_worker_route = rule.contains("\"inboundTag\"")
            && (rule.contains("test") || rule.contains("lan-tor") || rule.contains("vless-tor"));
        if !default_worker_route {
            continue;
        }
        if workers.is_empty() {
            set_route_target(rule, false, "blocked");
        } else if balancers.is_some() {
            set_route_target(rule, true, "tor-pool");
        } else {
            set_route_target(rule, false, &format!("tor-default-{}", workers[0].0));
        }
    }
    text.replace_range(rules..=rules_end, &format!("[{}]", rules_objects.join(",")));
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}
fn property_array(text: &str, key: &str, field: &str) -> io::Result<usize> {
    let at = text.find(&format!("\"{key}\"")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray required array '{field}' missing"),
        )
    })?;
    let colon = text[at..].find(':').map(|n| at + n + 1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray field '{field}' malformed"),
        )
    })?;
    let value = text[colon..].trim_start();
    if !value.starts_with('[') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray field '{field}' must be an array"),
        ));
    }
    Ok(text.len() - value.len())
}

fn set_route_target(rule: &mut String, balancer: bool, target: &str) {
    remove_string_field(rule, "balancerTag");
    remove_string_field(rule, "outboundTag");
    let key = if balancer {
        "balancerTag"
    } else {
        "outboundTag"
    };
    let insertion = rule.rfind('}').unwrap_or(rule.len());
    let prefix = if rule[..insertion].trim_end().ends_with('{') {
        ""
    } else {
        ","
    };
    rule.insert_str(insertion, &format!("{prefix}\"{key}\":\"{target}\""));
}

fn remove_string_field(object: &mut String, key: &str) {
    let Some(key_at) = object.find(&format!("\"{key}\"")) else {
        return;
    };
    let Some(colon_rel) = object[key_at..].find(':') else {
        return;
    };
    let value_start = key_at + colon_rel + 1;
    let Some(open_rel) = object[value_start..].find('"') else {
        return;
    };
    let open = value_start + open_rel;
    let mut escaped = false;
    let Some(close_rel) = object[open + 1..].char_indices().find_map(|(offset, ch)| {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(offset);
        }
        None
    }) else {
        return;
    };
    let value_end = open + close_rel + 2;
    if let Some(comma) = object[..key_at].rfind(',') {
        object.replace_range(comma..value_end, "");
    } else if let Some(comma_rel) = object[value_end..].find(',') {
        object.replace_range(key_at..value_end + comma_rel + 1, "");
    } else {
        object.replace_range(key_at..value_end, "");
    }
}
fn array_objects(array: &str) -> io::Result<Vec<String>> {
    let mut result = Vec::new();
    let mut start = None;
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escape = false;
    for (i, ch) in array.char_indices() {
        if quoted {
            if escape {
                escape = false
            } else if ch == '\\' {
                escape = true
            } else if ch == '"' {
                quoted = false
            };
            continue;
        }
        if ch == '"' {
            quoted = true;
            continue;
        }
        if ch == '{' {
            if depth == 0 {
                start = Some(i);
            }
            depth += 1;
        }
        if ch == '}' {
            depth -= 1;
            if depth == 0 {
                result.push(array[start.take().unwrap()..=i].to_string());
            }
        }
    }
    if depth != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "malformed Xray outbound array",
        ));
    }
    Ok(result)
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
    fn default_worker_config_routes_only_eligible_outbounds_and_fails_closed() {
        let p =
            std::env::temp_dir().join(format!("chetor-default-xray-{}.json", std::process::id()));
        fs::write(&p, r#"{"inbounds":[{"tag":"vless-tor"}],"outbounds":[{"tag":"tor-1","protocol":"socks"},{"tag":"blocked","protocol":"blackhole"}],"routing":{"balancers":[{"tag":"tor-pool","selector":["tor-"]}],"rules":[{"type":"field","inboundTag":["vless-tor"],"balancerTag":"tor-pool"}]}}"#).unwrap();
        configure_default_workers(&p, &[("direct".into(), 20000)]).unwrap();
        let one = fs::read_to_string(&p).unwrap();
        assert!(one.contains("tor-default-direct") && one.contains("20000"));
        assert!(one.contains("balancerTag") && one.contains("vless-tor"));
        configure_default_workers(&p, &[]).unwrap();
        let none = fs::read_to_string(&p).unwrap();
        assert!(none.contains("\"outboundTag\":\"blocked\""));
        assert!(!none.contains("tor-default-direct"));
        let _ = fs::remove_file(p);
    }
    #[test]
    fn minimal_acceptance_config_without_balancers_routes_directly_and_fails_closed() {
        let p =
            std::env::temp_dir().join(format!("chetor-xray-minimal-{}.json", std::process::id()));
        fs::write(
            &p,
            r#"{"log":{"loglevel":"warning"},"inbounds":[{"tag":"test","listen":"127.0.0.1","port":21080,"protocol":"socks"}],"outbounds":[{"tag":"tor-1","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19060}]}},{"tag":"tor-2","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19061}]}},{"tag":"tor-3","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19062}]}},{"tag":"tor-4","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19063}]}},{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"type":"field","inboundTag":["test"],"outboundTag":"tor-1"}]}}"#,
        )
        .unwrap();

        configure_default_workers(&p, &[]).unwrap();
        let closed = fs::read_to_string(&p).unwrap();
        assert!(closed.contains("\"outboundTag\":\"blocked\""));
        assert!(!closed.contains("balancerTag"));
        assert!(!closed.contains("tor-default-"));
        assert!(!closed.contains("19060"));

        configure_default_workers(&p, &[("snowflake".into(), 20002)]).unwrap();
        let routed = fs::read_to_string(&p).unwrap();
        assert!(routed.contains("tor-default-snowflake"));
        assert!(routed.contains("\"port\":20002"));
        assert!(routed.contains("\"outboundTag\":\"tor-default-snowflake\""));
        assert!(!routed.contains("balancerTag"));
        assert!(!routed.contains("19060"));

        fs::write(&p, r#"{"outbounds":[],"routing":{}}"#).unwrap();
        let error = configure_default_workers(&p, &[]).unwrap_err();
        assert!(error.to_string().contains("routing.rules"));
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
