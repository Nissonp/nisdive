use nisdive_schema::{DesktopAction, DispatchReport, LaneId};

pub struct ExecutionGrant {
    pub decision_id: String,
    pub lane: LaneId,
    pub risk: String,
    /// Foreground the decision was made for. The executor compares this
    /// again immediately before sending a click or key.
    pub expected_process: String,
    pub expected_title: String,
}

/// The only way an authorized action leaves the policy engine.
///
/// The shell cannot send input itself. On Windows, `nisdive-policyd` supplies
/// a Win32 backend. Other builds keep `DeferredExecutor`, which records the
/// grant and does not pretend a click was sent.
pub trait Executor: Send {
    fn mode(&self) -> &'static str {
        "unspecified"
    }

    fn execute(&mut self, action: &DesktopAction, grant: &ExecutionGrant) -> DispatchReport;
}

pub struct DeferredExecutor;

impl Executor for DeferredExecutor {
    fn mode(&self) -> &'static str {
        "deferred-phase-1"
    }

    fn execute(&mut self, _action: &DesktopAction, _grant: &ExecutionGrant) -> DispatchReport {
        DispatchReport::Deferred {
            reason: "This build authorizes the action inside the policy process and does not send OS input.".into(),
        }
    }
}

#[derive(Debug, Default)]
pub struct RecordingExecutor {
    pub calls: Vec<DesktopAction>,
}

impl Executor for RecordingExecutor {
    fn execute(&mut self, action: &DesktopAction, _grant: &ExecutionGrant) -> DispatchReport {
        self.calls.push(action.clone());
        DispatchReport::Performed
    }
}

impl Executor for std::sync::Arc<std::sync::Mutex<RecordingExecutor>> {
    fn execute(&mut self, action: &DesktopAction, grant: &ExecutionGrant) -> DispatchReport {
        self.lock().expect("executor lock").execute(action, grant)
    }
}
