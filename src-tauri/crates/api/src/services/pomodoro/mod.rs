//! The pomodoro timer. It runs in the API process on every system: the Electron shell
//! and the resident process send commands and receive states through [`protocol`].

pub mod protocol;
pub mod service;
pub mod timer;

pub use service::{Completion, Event, PomodoroError, PomodoroService};
