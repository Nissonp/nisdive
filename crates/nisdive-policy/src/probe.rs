/// Live foreground window, read by the policy process immediately before input.
///
/// `Unavailable` means this build has no OS probe (the Phase 1 path). A real
/// probe that cannot read the window fails closed.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveWindow {
    pub process: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeRead {
    Unavailable,
    Failed,
    Ready(LiveWindow),
}

pub trait ForegroundProbe: Send {
    fn read(&mut self) -> ProbeRead;
}

pub struct NoProbe;

impl ForegroundProbe for NoProbe {
    fn read(&mut self) -> ProbeRead {
        ProbeRead::Unavailable
    }
}

/// Test probe. An empty queue means "no further reading", which skips the check.
pub struct ScriptedProbe {
    next: std::collections::VecDeque<ProbeRead>,
}

impl ScriptedProbe {
    pub fn new(reads: impl IntoIterator<Item = ProbeRead>) -> Self {
        Self {
            next: reads.into_iter().collect(),
        }
    }
}

impl ForegroundProbe for ScriptedProbe {
    fn read(&mut self) -> ProbeRead {
        self.next.pop_front().unwrap_or(ProbeRead::Unavailable)
    }
}
