//! MVP of the resident process: API, tray and pomodoro in one small binary.
//! Electron (`life-board-window`, next to this binary) runs only while a window is open.
//! Linux only. Nothing ships it yet; see `docs/plano-processo-leve.md`.

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("The resident process only runs on Linux.");
    std::process::ExitCode::FAILURE
}
