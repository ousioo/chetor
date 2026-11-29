use std::{collections::BTreeMap, fs, io, path::Path};

/// Read-only network metadata supplied by a host-side integration, when available.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkMetadata {
    pub interface: Option<String>,
    pub connection_profile: Option<String>,
    pub provider: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityStatus {
    /// Operator-configured network identity. This is an explicit assertion.
    Verified,
    /// Some host metadata exists, but no authoritative identity was supplied.
    Incomplete,
    /// No usable identity information is available.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityComparison {
    Same,
    Different,
    Indeterminate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkIdentity {
    pub stable_id: Option<String>,
    pub status: IdentityStatus,
    pub explicit_id: Option<String>,
    pub interface: Option<String>,
    pub connection_profile: Option<String>,
    pub provider: Option<String>,
}

impl NetworkIdentity {
    pub fn new(explicit_id: Option<&str>, metadata: NetworkMetadata) -> Result<Self, String> {
        let explicit_id = explicit_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| {
                validate_explicit_id(value)?;
                Ok::<String, String>(normalize(value))
            })
            .transpose()?;
        let interface = normalize_optional(metadata.interface);
        let connection_profile = normalize_optional(metadata.connection_profile);
        let provider = normalize_optional(metadata.provider);
        let status = if explicit_id.is_some() {
            IdentityStatus::Verified
        } else if interface.is_some() || connection_profile.is_some() || provider.is_some() {
            IdentityStatus::Incomplete
        } else {
            IdentityStatus::Unknown
        };
        let stable_id = explicit_id
            .as_deref()
            .map(|id| fingerprint(&[("explicit", id)]))
            .or_else(|| {
                let parts = [
                    ("interface", interface.as_deref()),
                    ("profile", connection_profile.as_deref()),
                    ("provider", provider.as_deref()),
                ];
                let present = parts
                    .into_iter()
                    .filter_map(|(key, value)| value.map(|value| (key, value)))
                    .collect::<Vec<_>>();
                (!present.is_empty()).then(|| fingerprint(&present))
            });
        Ok(Self {
            stable_id,
            status,
            explicit_id,
            interface,
            connection_profile,
            provider,
        })
    }

    pub fn compare(&self, other: &Self) -> IdentityComparison {
        match (&self.stable_id, &other.stable_id) {
            (Some(left), Some(right)) if left == right => IdentityComparison::Same,
            (Some(_), Some(_)) => IdentityComparison::Different,
            _ => IdentityComparison::Indeterminate,
        }
    }

    /// Read an allowlisted, host-generated metadata file from a read-only mount.
    /// Accepted keys: `interface`, `connection_profile`, and `provider`.
    pub fn read_host_metadata(path: &Path) -> io::Result<NetworkMetadata> {
        let text = fs::read_to_string(path)?;
        if text.len() > 4096 {
            return Err(invalid_metadata("metadata file exceeds 4096 bytes"));
        }
        let mut values = BTreeMap::new();
        for (line_number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=').ok_or_else(|| {
                invalid_metadata(&format!("line {} must use key=value", line_number + 1))
            })?;
            let key = key.trim();
            if !matches!(key, "interface" | "connection_profile" | "provider") {
                return Err(invalid_metadata(&format!(
                    "unsupported metadata key '{key}'"
                )));
            }
            let value = value.trim();
            if value.len() > 256 || value.chars().any(char::is_control) {
                return Err(invalid_metadata(&format!("invalid value for '{key}'")));
            }
            if values.insert(key.to_string(), value.to_string()).is_some() {
                return Err(invalid_metadata(&format!("duplicate metadata key '{key}'")));
            }
        }
        Ok(NetworkMetadata {
            interface: values.remove("interface").filter(|v| !v.is_empty()),
            connection_profile: values
                .remove("connection_profile")
                .filter(|v| !v.is_empty()),
            provider: values.remove("provider").filter(|v| !v.is_empty()),
        })
    }
}

pub fn validate_explicit_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
    {
        return Err(
            "network_identity_id must be 1..128 ASCII letters, digits, '.', '_', ':', or '-'"
                .into(),
        );
    }
    Ok(())
}

fn normalize_optional(value: Option<String>) -> Option<String> {
    value
        .map(|value| normalize(&value))
        .filter(|value| !value.is_empty())
}

fn normalize(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

// Stable, non-cryptographic FNV-1a fingerprint. Length-prefixing prevents
// ambiguous concatenations; this identifier is for grouping, not authentication.
fn fingerprint(parts: &[(&str, &str)]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for (key, value) in parts {
        for part in [key.as_bytes(), value.as_bytes()] {
            for byte in (part.len() as u64).to_le_bytes().iter().chain(part.iter()) {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
        }
    }
    format!("network-v1-{hash:016x}")
}

fn invalid_metadata(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivalent_network_metadata_has_stable_fingerprint() {
        let left = NetworkIdentity::new(
            None,
            NetworkMetadata {
                interface: Some("  WLAN0 ".into()),
                connection_profile: Some("Home WiFi".into()),
                provider: Some("Example ISP".into()),
            },
        )
        .unwrap();
        let right = NetworkIdentity::new(
            None,
            NetworkMetadata {
                interface: Some("wlan0".into()),
                connection_profile: Some("home   wifi".into()),
                provider: Some("example isp".into()),
            },
        )
        .unwrap();
        assert_eq!(left.stable_id, right.stable_id);
        assert_eq!(left.compare(&right), IdentityComparison::Same);
        assert_eq!(left.status, IdentityStatus::Incomplete);
    }

    #[test]
    fn distinct_networks_and_changed_supplied_identities_compare_differently() {
        let one = NetworkIdentity::new(
            None,
            NetworkMetadata {
                connection_profile: Some("home".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        let two = NetworkIdentity::new(
            None,
            NetworkMetadata {
                connection_profile: Some("mobile".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        assert_eq!(one.compare(&two), IdentityComparison::Different);
    }

    #[test]
    fn absent_metadata_is_unknown_and_cannot_claim_a_change() {
        let unknown = NetworkIdentity::new(None, NetworkMetadata::default()).unwrap();
        assert_eq!(unknown.status, IdentityStatus::Unknown);
        assert_eq!(unknown.stable_id, None);
        assert_eq!(unknown.compare(&unknown), IdentityComparison::Indeterminate);
    }

    #[test]
    fn explicit_id_overrides_observed_attributes() {
        let left = NetworkIdentity::new(
            Some("House-Network"),
            NetworkMetadata {
                interface: Some("wlan0".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        let right = NetworkIdentity::new(
            Some("house-network"),
            NetworkMetadata {
                interface: Some("eth0".into()),
                provider: Some("different isp".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        assert_eq!(left.status, IdentityStatus::Verified);
        assert_eq!(left.stable_id, right.stable_id);
        assert_eq!(left.compare(&right), IdentityComparison::Same);
        assert!(NetworkIdentity::new(Some("bad identity"), NetworkMetadata::default()).is_err());
    }

    #[test]
    fn host_metadata_parser_only_accepts_sanitized_allowlisted_fields() {
        let path = std::env::temp_dir().join(format!(
            "chetor-network-metadata-{}.txt",
            std::process::id()
        ));
        fs::write(
            &path,
            "# host supplied; mounted read-only\ninterface=enp3s0\nconnection_profile=office\nprovider=Example ISP\n",
        )
        .unwrap();
        let parsed = NetworkIdentity::read_host_metadata(&path).unwrap();
        let identity = NetworkIdentity::new(None, parsed).unwrap();
        assert_eq!(identity.interface.as_deref(), Some("enp3s0"));
        assert_eq!(identity.status, IdentityStatus::Incomplete);
        fs::write(&path, "wifi_password=never-accepted\n").unwrap();
        assert!(NetworkIdentity::read_host_metadata(&path).is_err());
        let _ = fs::remove_file(path);
    }
}
