//! Restricted VLESS TCP/TLS client configuration; no destination resolution.
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use std::net::IpAddr;

/// Parse JSON without silently discarding duplicate object keys.
pub(crate) fn parse_unique(bytes: &[u8]) -> Result<Value, &'static str> {
    use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
    struct Unique(Value);
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Check;
            impl<'de> Visitor<'de> for Check {
                type Value = Unique;
                fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                    formatter.write_str("unique-key JSON")
                }
                fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Unique, E> {
                    Ok(Unique(Value::Bool(value)))
                }
                fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Unique, E> {
                    Ok(Unique(Value::Number(value.into())))
                }
                fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Unique, E> {
                    Ok(Unique(Value::Number(value.into())))
                }
                fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Unique, E> {
                    serde_json::Number::from_f64(value)
                        .map(|n| Unique(Value::Number(n)))
                        .ok_or_else(|| E::custom("invalid number"))
                }
                fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Unique, E> {
                    Ok(Unique(Value::String(value.to_owned())))
                }
                fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Unique, E> {
                    Ok(Unique(Value::String(value)))
                }
                fn visit_none<E: serde::de::Error>(self) -> Result<Unique, E> {
                    Ok(Unique(Value::Null))
                }
                fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                    Ok(Unique(Value::Null))
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
                    let mut values = Vec::new();
                    while let Some(Unique(value)) = seq.next_element()? {
                        values.push(value);
                    }
                    Ok(Unique(Value::Array(values)))
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
                    let mut values = serde_json::Map::new();
                    while let Some((key, Unique(value))) = map.next_entry::<String, Unique>()? {
                        if values.insert(key, value).is_some() {
                            return Err(serde::de::Error::custom("duplicate object key"));
                        }
                    }
                    Ok(Unique(Value::Object(values)))
                }
            }
            deserializer.deserialize_any(Check)
        }
    }
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let Unique(value) = Unique::deserialize(&mut parser).map_err(|_| "invalid JSON")?;
    parser.end().map_err(|_| "invalid JSON")?;
    Ok(value)
}

pub(crate) fn client(config: &Value, options: &Value) -> Result<Value, &'static str> {
    let opts = options.as_object().ok_or("invalid request")?;
    if opts
        .keys()
        .any(|k| !matches!(k.as_str(), "address" | "port" | "server_name"))
    {
        return Err("invalid request");
    }
    let inbound = single_inbound(config)?;
    let settings = inbound
        .get("settings")
        .and_then(Value::as_object)
        .ok_or("unavailable")?;
    let clients = settings
        .get("clients")
        .and_then(Value::as_array)
        .ok_or("unavailable")?;
    if clients.len() != 1 {
        return Err("unsupported configuration");
    }
    let uuid = clients[0]
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| valid_uuid(s))
        .ok_or("unavailable")?;
    let flow = clients[0]
        .get("flow")
        .map(|v| v.as_str().ok_or("unsupported configuration"))
        .transpose()?
        .unwrap_or("");
    if !matches!(flow, "" | "xtls-rprx-vision") {
        return Err("unsupported configuration");
    }
    if settings
        .get("decryption")
        .and_then(Value::as_str)
        .unwrap_or("none")
        != "none"
    {
        return Err("unsupported configuration");
    }
    let stream = inbound
        .get("streamSettings")
        .and_then(Value::as_object)
        .ok_or("unavailable")?;
    if stream
        .get("network")
        .and_then(Value::as_str)
        .unwrap_or("tcp")
        != "tcp"
        || stream.get("security").and_then(Value::as_str) != Some("tls")
    {
        return Err("unsupported configuration");
    }
    let tls = stream
        .get("tlsSettings")
        .and_then(Value::as_object)
        .ok_or("unavailable")?;
    if tls
        .get("certificates")
        .and_then(Value::as_array)
        .is_none_or(|certificates| {
            certificates.is_empty()
                || certificates.iter().any(|entry| {
                    let present = |name: &str| {
                        entry.get(name).is_some_and(|value| match value {
                            Value::String(s) => !s.is_empty(),
                            Value::Array(a) => !a.is_empty(),
                            _ => false,
                        })
                    };
                    !(present("certificateFile") || present("certificate"))
                        || !(present("keyFile") || present("key"))
                })
        })
    {
        return Err("unavailable");
    }
    if let Some(tcp) = stream.get("tcpSettings") {
        let tcp = tcp.as_object().ok_or("unsupported configuration")?;
        if tcp
            .get("header")
            .is_some_and(|header| header.get("type").and_then(Value::as_str) != Some("none"))
            || tcp
                .get("acceptProxyProtocol")
                .is_some_and(|v| v != &Value::Bool(false))
        {
            return Err("unsupported configuration");
        }
    }
    let default_port = inbound
        .get("port")
        .and_then(Value::as_u64)
        .filter(|p| (1..=65535).contains(p))
        .ok_or("unsupported configuration")?;
    let port = match opts.get("port") {
        None => default_port,
        Some(v) => v
            .as_u64()
            .filter(|p| (1..=65535).contains(p))
            .ok_or("invalid port")?,
    };
    let address = match opts.get("address") {
        None => "127.0.0.1",
        Some(v) => v
            .as_str()
            .filter(|s| valid_host(s))
            .ok_or("invalid address")?,
    };
    let server_name = match opts.get("server_name") {
        Some(v) => Some(
            v.as_str()
                .filter(|s| valid_host(s))
                .ok_or("invalid server name")?,
        ),
        None => match tls.get("serverName") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|s| valid_host(s))
                    .ok_or("unsupported configuration")?,
            ),
        },
    };
    let alpn = match tls.get("alpn") {
        None => Vec::new(),
        Some(v) => {
            let a = v.as_array().ok_or("unsupported configuration")?;
            let mut out = Vec::new();
            for item in a {
                let item = item
                    .as_str()
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 255
                            && s.bytes().all(|c| c.is_ascii_graphic() && c != b',')
                    })
                    .ok_or("unsupported configuration")?;
                out.push(item);
            }
            out
        }
    };
    let host = if address.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{address}]")
    } else {
        address.to_owned()
    };
    let mut uri = format!("vless://{uuid}@{host}:{port}?encryption=none&security=tls&type=tcp");
    if let Some(name) = server_name {
        uri.push_str("&sni=");
        uri.push_str(&percent(name));
    }
    if !alpn.is_empty() {
        uri.push_str("&alpn=");
        uri.push_str(&percent(&alpn.join(",")));
    }
    if !flow.is_empty() {
        uri.push_str("&flow=");
        uri.push_str(&percent(flow));
    }
    uri.push_str("#CHETOR");
    Ok(
        json!({"uuid":uuid,"address":address,"port":port,"transport":"tcp","security":"tls","server_name":server_name,"alpn":alpn,"flow":flow,"uri":uri}),
    )
}
fn single_inbound(config: &Value) -> Result<&Value, &'static str> {
    let inbounds = config
        .get("inbounds")
        .and_then(Value::as_array)
        .ok_or("unavailable")?;
    let mut found = inbounds
        .iter()
        .filter(|v| v.get("protocol").and_then(Value::as_str) == Some("vless"));
    let inbound = found.next().ok_or("unavailable")?;
    if found.next().is_some() {
        return Err("unsupported configuration");
    }
    Ok(inbound)
}
pub(crate) fn rotate(config: &mut Value) -> Result<(), &'static str> {
    let inbound = single_inbound(config)?;
    let clients = inbound
        .get("settings")
        .and_then(|s| s.get("clients"))
        .and_then(Value::as_array)
        .ok_or("unavailable")?;
    if clients.len() > 1 {
        return Err("unsupported configuration");
    }
    if let Some(client) = clients.first() {
        let object = client.as_object().ok_or("unsupported configuration")?;
        match object.get("id") {
            None | Some(Value::Null) => {}
            Some(Value::String(id)) if id.is_empty() => {}
            Some(Value::String(_)) => {
                self::client(config, &json!({}))?;
            }
            Some(_) => return Err("unsupported configuration"),
        }
    }
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "randomness unavailable")?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    );
    let inbounds = config
        .get_mut("inbounds")
        .and_then(Value::as_array_mut)
        .ok_or("unavailable")?;
    let inbound = inbounds
        .iter_mut()
        .find(|x| x.get("protocol").and_then(Value::as_str) == Some("vless"))
        .ok_or("unavailable")?;
    let clients = inbound
        .get_mut("settings")
        .and_then(|s| s.get_mut("clients"))
        .and_then(Value::as_array_mut)
        .ok_or("unavailable")?;
    if clients.is_empty() {
        clients.push(json!({"id": uuid}));
    } else {
        clients[0]["id"] = Value::String(uuid);
    }
    self::client(config, &json!({}))?;
    Ok(())
}

fn valid_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn valid_host(s: &str) -> bool {
    if s.parse::<IpAddr>().is_ok() {
        return true;
    }
    if s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return false;
    }
    !s.is_empty()
        && s.len() <= 253
        && s.is_ascii()
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
fn percent(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Value {
        json!({"inbounds":[{"protocol":"vless","port":443,"settings":{"decryption":"none","clients":[{"id":"00000000-0000-4000-8000-000000000001"}]},"streamSettings":{"network":"tcp","security":"tls","tlsSettings":{"certificates":[{"certificateFile":"fixture","keyFile":"fixture"}],"alpn":["h2","http/1.1"]}}}],"routing":{"rules":[]}})
    }
    #[test]
    fn uri_validates_and_encodes_input() {
        let v = client(
            &fixture(),
            &json!({"address":"2001:db8::1","port":8443,"server_name":"example.org"}),
        )
        .unwrap();
        let u = v["uri"].as_str().unwrap();
        assert!(u.contains("@[2001:db8::1]:8443?"));
        assert!(u.contains("sni=example.org"));
        assert!(u.contains("alpn=h2%2Chttp%2F1.1"));
        assert!(!v.to_string().contains("certificateFile"));
        assert!(!v.to_string().contains("keyFile"));
        assert_eq!(
            client(&fixture(), &json!({})).unwrap()["address"],
            "127.0.0.1"
        );
        for o in [
            json!({"address":"evil@host"}),
            json!({"port":0}),
            json!({"server_name":"example/evil"}),
            json!({"other":1}),
        ] {
            assert!(client(&fixture(), &o).is_err());
        }
    }
    #[test]
    fn strict_json_rejects_duplicate_nested_keys() {
        assert!(parse_unique(br#"{"outer":{"id":"a","id":"b"}}"#).is_err());
        assert!(parse_unique(br#"{"address":"a","address":"b"}"#).is_err());
        assert!(parse_unique(br#"{"outer":{"id":"a"}}"#).is_ok());
    }

    #[test]
    fn uuid_creation_and_unsupported_configurations() {
        let mut v = fixture();
        v["inbounds"][0]["settings"]["clients"] = json!([]);
        rotate(&mut v).unwrap();
        assert!(valid_uuid(
            v["inbounds"][0]["settings"]["clients"][0]["id"]
                .as_str()
                .unwrap()
        ));
        let mut incomplete = fixture();
        incomplete["inbounds"][0]["streamSettings"]["tlsSettings"]["certificates"] = json!([{}]);
        assert!(client(&incomplete, &json!({})).is_err());
        let mut other = fixture();
        other["inbounds"][0]["streamSettings"]["network"] = json!("ws");
        assert_eq!(client(&other, &json!({})), Err("unsupported configuration"));
        let mut multi = fixture();
        multi["inbounds"][0]["settings"]["clients"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"00000000-0000-4000-8000-000000000002"}));
        assert!(rotate(&mut multi).is_err());
    }

    #[test]
    fn rotation_preserves_unrelated_configuration() {
        let mut v = fixture();
        let before = v.clone();
        rotate(&mut v).unwrap();
        assert_ne!(
            v["inbounds"][0]["settings"]["clients"][0]["id"],
            before["inbounds"][0]["settings"]["clients"][0]["id"]
        );
        assert_eq!(v["routing"], before["routing"]);
        assert!(client(&v, &json!({})).is_ok());
    }
}
