use std::cmp::Ordering;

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
