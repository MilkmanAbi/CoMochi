//! What each mode allows, in one table.

use crate::platform::{ControlRequest, InputRules};
use comochi_proto::Mode;
use std::time::Duration;

/// Before acting in a hands-off session, the person must have been idle this long.
pub const HANDSOFF_IDLE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct Behaviour {
    pub input: InputRules,
    /// Bring the target to the front before acting, so the person can follow.
    pub bring_forward: bool,
    /// Keep the person's window in front.
    pub protect_focus: bool,
    /// Refuse to act on the window the person is using.
    pub avoid_users_window: bool,
    /// The person's input pauses the agent.
    pub pause_on_touch: bool,
    /// What to show and watch while acting, if anything.
    pub control: Option<ControlRequest>,
}

pub fn of(mode: Mode) -> Behaviour {
    let real = InputRules {
        real_input: true,
        prefer_real: true,
    };
    match mode {
        Mode::Takeover => Behaviour {
            input: real,
            bring_forward: true,
            protect_focus: false,
            avoid_users_window: false,
            pause_on_touch: false,
            control: Some(ControlRequest {
                stop_key: true,
                banner: None,
                keep_display_on: false,
                linger: Duration::ZERO,
            }),
        },
        Mode::HandsOff => Behaviour {
            input: real,
            bring_forward: true,
            protect_focus: false,
            avoid_users_window: false,
            pause_on_touch: true,
            control: Some(ControlRequest {
                stop_key: true,
                banner: Some("CoMochi is using this PC. Please do not touch. Esc stops it.".into()),
                keep_display_on: true,
                // The agent thinks between calls; the notice stays meanwhile.
                linger: Duration::from_secs(60),
            }),
        },
        Mode::Background => Behaviour {
            input: InputRules::default(),
            bring_forward: false,
            protect_focus: true,
            avoid_users_window: true,
            pause_on_touch: false,
            control: None,
        },
        // Seen from inside the separate desktop: everything is the agent's.
        Mode::Separate => Behaviour {
            input: real,
            bring_forward: true,
            protect_focus: false,
            avoid_users_window: false,
            pause_on_touch: false,
            control: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_background_is_forbidden_real_input() {
        for mode in Mode::ALL {
            let b = of(mode);
            assert_eq!(b.input.real_input, mode != Mode::Background, "{mode:?}");
            assert_eq!(b.protect_focus, mode == Mode::Background, "{mode:?}");
        }
        assert!(of(Mode::HandsOff).pause_on_touch);
        assert!(!of(Mode::Takeover).pause_on_touch);
    }
}
