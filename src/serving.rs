use std::cmp::Ordering;

pub(crate) const DEFAULT_ADAPTER_PORT_BASE: u16 = 22000;
pub(crate) const CUSTOM_ADAPTER_PORT_BASE: u16 = 22005;
pub(crate) const DEFAULT_DNS_PORT_BASE: u16 = 23000;
pub(crate) const CUSTOM_DNS_PORT_BASE: u16 = 23005;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WorkerSubsystem {
    Default,
    Custom,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EligibleServingWorker {
    pub subsystem: WorkerSubsystem,
    pub id: String,
    pub socks_port: u16,
}

impl EligibleServingWorker {
    pub fn outbound_tag(&self) -> String {
        let subsystem = match self.subsystem {
            WorkerSubsystem::Default => "default",
            WorkerSubsystem::Custom => "custom",
        };
        format!("tor-shared-{subsystem}-{}", self.id)
    }

    pub fn adapter_port(&self) -> Option<u16> {
        match self.subsystem {
            WorkerSubsystem::Default => {
                let offset = match self.id.as_str() {
                    "direct" => 0,
                    "obfs4" => 1,
                    "snowflake" => 2,
                    "snowflake-amp" => 3,
                    "meek" => 4,
                    _ => return None,
                };
                Some(DEFAULT_ADAPTER_PORT_BASE + offset)
            }
            WorkerSubsystem::Custom => {
                let id = self.id.parse::<u16>().ok()?;
                (1..=10)
                    .contains(&id)
                    .then_some(CUSTOM_ADAPTER_PORT_BASE + id - 1)
            }
        }
    }
}

impl Ord for EligibleServingWorker {
    fn cmp(&self, other: &Self) -> Ordering {
        subsystem_order(self.subsystem)
            .cmp(&subsystem_order(other.subsystem))
            .then_with(|| self.id.cmp(&other.id))
            .then_with(|| self.socks_port.cmp(&other.socks_port))
    }
}

impl PartialOrd for EligibleServingWorker {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn subsystem_order(subsystem: WorkerSubsystem) -> u8 {
    match subsystem {
        WorkerSubsystem::Default => 0,
        WorkerSubsystem::Custom => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn adapter_and_dns_ports_are_unique_and_disjoint_from_worker_ports() {
        let default_adapters = (0..5)
            .map(|offset| DEFAULT_ADAPTER_PORT_BASE + offset)
            .collect::<Vec<_>>();
        let custom_adapters = (0..10)
            .map(|offset| CUSTOM_ADAPTER_PORT_BASE + offset)
            .collect::<Vec<_>>();
        let default_dns = (0..5)
            .map(|offset| DEFAULT_DNS_PORT_BASE + offset)
            .collect::<Vec<_>>();
        let custom_dns = (0..10)
            .map(|offset| CUSTOM_DNS_PORT_BASE + offset)
            .collect::<Vec<_>>();
        let all = default_adapters
            .iter()
            .chain(&custom_adapters)
            .chain(&default_dns)
            .chain(&custom_dns)
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(all.len(), 30);
        assert_eq!(all.iter().copied().collect::<HashSet<_>>().len(), all.len());
        assert!(all.iter().all(|port| (22000..=23014).contains(port)));
        assert!(all.iter().all(|port| !((19060..=19174).contains(port)
            || (20000..=20104).contains(port)
            || (21080..=21446).contains(port)
            || *port == 28780)));
    }

    #[test]
    fn custom_tester_ids_have_no_shared_adapter_allocation() {
        for id in 11..=15 {
            let worker = EligibleServingWorker {
                subsystem: WorkerSubsystem::Custom,
                id: id.to_string(),
                socks_port: 19059 + id,
            };
            assert_eq!(worker.adapter_port(), None);
        }
    }
}
