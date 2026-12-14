//! The VM power state machine.
//!
//! This exists so that a power request can never be issued twice for the same transition,
//! and so the API can answer "already in that state" instead of firing a redundant
//! hypervisor call. Proxmox will happily accept `start` on a running VM and hand back a
//! task that fails 400 ms later; we refuse it up front.

use serde::{Deserialize, Serialize};

/// Guest state as reported by the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VmState {
    Running,
    Stopped,
    Paused,
    /// Saved to disk (`qm suspend --todisk`). Proxmox reports `stopped`; the distinction
    /// matters because `resume` is only legal from here.
    Suspended,
    /// Provider did not answer; never assume stopped.
    Unknown,
}

impl VmState {
    pub fn is_live(self) -> bool {
        matches!(self, VmState::Running | VmState::Paused)
    }
}

/// A power operation a customer or admin may request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Start,
    /// ACPI shutdown, waits for the guest OS. Graceful.
    Shutdown,
    /// Pull the plug. Only used when shutdown hangs or the customer asks for it.
    Stop,
    /// ACPI reboot.
    Reboot,
    /// Hard reset.
    Reset,
    Pause,
    Resume,
    /// Save state to disk and power off (`todisk=1`).
    Suspend,
}

/// The decision for one action against one state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerIntent {
    /// Fire the provider call.
    Proceed,
    /// The guest is already there: return success-shaped response without touching it.
    AlreadyInState,
    /// Illegal transition: 409 to the caller.
    Reject(&'static str),
}

impl PowerAction {
    pub fn as_str(self) -> &'static str {
        match self {
            PowerAction::Start => "start",
            PowerAction::Shutdown => "shutdown",
            PowerAction::Stop => "stop",
            PowerAction::Reboot => "reboot",
            PowerAction::Reset => "reset",
            PowerAction::Pause => "pause",
            PowerAction::Resume => "resume",
            PowerAction::Suspend => "suspend",
        }
    }

    /// True when the action destroys the running guest's memory state.
    pub fn is_disruptive(self) -> bool {
        !matches!(self, PowerAction::Start)
    }

    /// True when the action is expected to stop a running workload (needs a confirmation
    /// flag from the caller for that action to be allowed).
    pub fn requires_confirmation(self) -> bool {
        matches!(
            self,
            PowerAction::Stop | PowerAction::Reset | PowerAction::Suspend
        )
    }

    pub fn target_state(self) -> VmState {
        match self {
            PowerAction::Start | PowerAction::Resume => VmState::Running,
            PowerAction::Shutdown | PowerAction::Stop => VmState::Stopped,
            PowerAction::Reboot | PowerAction::Reset => VmState::Running,
            PowerAction::Pause => VmState::Paused,
            PowerAction::Suspend => VmState::Suspended,
        }
    }

    pub fn decide(self, state: VmState) -> PowerIntent {
        use PowerAction::*;
        use PowerIntent::{AlreadyInState, Proceed, Reject};
        use VmState::*;

        match (self, state) {
            // Never act on an unknown state: the provider did not answer, and guessing
            // "probably stopped" is how a running customer VM gets hard-killed.
            (_, Unknown) => {
                Reject("The hypervisor has not reported this VM's state yet; retry shortly.")
            }

            (Start, Stopped) => Proceed,
            (Start, Suspended) => Reject("This VM is suspended; resume it instead of starting it."),
            (Start, Running | Paused) => AlreadyInState,

            (Shutdown | Stop, Running | Paused) => Proceed,
            (Shutdown | Stop, Stopped | Suspended) => AlreadyInState,

            (Reboot | Reset, Running) => Proceed,
            (Reboot | Reset, Paused) => Reject("Resume the VM before restarting it."),
            (Reboot | Reset, Stopped | Suspended) => {
                Reject("The VM is not running, so there is nothing to restart.")
            }

            (Pause, Running) => Proceed,
            (Pause, Paused) => AlreadyInState,
            (Pause, Stopped | Suspended) => Reject("Only a running VM can be paused."),

            (Resume, Paused) => Proceed,
            (Resume, Suspended) => Proceed,
            (Resume, Running) => AlreadyInState,
            (Resume, Stopped) => Reject("The VM is stopped; start it instead."),

            (Suspend, Running) => Proceed,
            (Suspend, Paused) => Reject("Resume the VM before suspending it to disk."),
            (Suspend, Suspended) => AlreadyInState,
            (Suspend, Stopped) => Reject("Only a running VM can be suspended."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PowerAction::*;
    use PowerIntent::*;
    use VmState::*;

    #[test]
    fn start_only_from_stopped() {
        assert_eq!(Start.decide(Stopped), Proceed);
        assert_eq!(Start.decide(Running), AlreadyInState);
        assert_eq!(Start.decide(Paused), AlreadyInState);
        assert!(matches!(Start.decide(Suspended), Reject(_)));
        assert!(matches!(Start.decide(Unknown), Reject(_)));
    }

    #[test]
    fn stop_is_idempotent_on_stopped() {
        assert_eq!(Stop.decide(Stopped), AlreadyInState);
        assert_eq!(Shutdown.decide(Suspended), AlreadyInState);
        assert_eq!(Stop.decide(Running), Proceed);
        assert_eq!(Stop.decide(Paused), Proceed);
    }

    #[test]
    fn restart_requires_running() {
        assert_eq!(Reboot.decide(Running), Proceed);
        assert_eq!(Reset.decide(Running), Proceed);
        assert!(matches!(Reboot.decide(Stopped), Reject(_)));
        assert!(matches!(Reset.decide(Paused), Reject(_)));
    }

    #[test]
    fn pause_resume_round_trip() {
        assert_eq!(Pause.decide(Running), Proceed);
        assert_eq!(Pause.decide(Paused), AlreadyInState);
        assert_eq!(Resume.decide(Paused), Proceed);
        assert_eq!(Resume.decide(Running), AlreadyInState);
        assert!(matches!(Resume.decide(Stopped), Reject(_)));
    }

    #[test]
    fn suspend_and_resume_from_disk() {
        assert_eq!(Suspend.decide(Running), Proceed);
        assert_eq!(Suspend.decide(Suspended), AlreadyInState);
        assert_eq!(Resume.decide(Suspended), Proceed);
        assert!(matches!(Suspend.decide(Stopped), Reject(_)));
    }

    #[test]
    fn unknown_never_proceeds() {
        for a in [Start, Shutdown, Stop, Reboot, Reset, Pause, Resume, Suspend] {
            assert!(
                matches!(a.decide(Unknown), Reject(_)),
                "{a:?} proceeded on Unknown"
            );
        }
    }

    #[test]
    fn destructive_actions_need_confirmation() {
        assert!(Stop.requires_confirmation());
        assert!(Reset.requires_confirmation());
        assert!(Suspend.requires_confirmation());
        assert!(!Start.requires_confirmation());
        assert!(!Shutdown.requires_confirmation());
        assert!(!Reboot.requires_confirmation());
    }
}
