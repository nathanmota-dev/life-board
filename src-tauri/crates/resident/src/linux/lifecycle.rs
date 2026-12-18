//! What the resident process does when the window is gone.

use life_board_api::services::pomodoro::timer::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Stay,
    Quit,
}

/// Closing the window always ends Electron. The resident process goes on only while something
/// needs it: the "keep in background" option, or a pomodoro that is running or paused.
pub fn after_window_closed(keep_in_background: bool, timer: Status) -> Decision {
    if keep_in_background || timer != Status::Idle { Decision::Stay } else { Decision::Quit }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_only_while_something_needs_it() {
        for (keep, timer, expected) in [
            (false, Status::Idle, Decision::Quit),
            (false, Status::Running, Decision::Stay),
            (false, Status::Paused, Decision::Stay),
            (true, Status::Idle, Decision::Stay),
            (true, Status::Running, Decision::Stay),
            (true, Status::Paused, Decision::Stay),
        ] {
            assert_eq!(after_window_closed(keep, timer), expected, "keep={keep} timer={timer:?}");
        }
    }
}
