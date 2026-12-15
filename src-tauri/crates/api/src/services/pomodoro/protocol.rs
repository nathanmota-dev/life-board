//! The pomodoro messages of the sidecar protocol: one JSON object per line.
//!
//! The shell sends `pomodoro-dispatch` (`command`), `pomodoro-update-settings` (`patch`),
//! `pomodoro-preserve-update` and `pomodoro-cancel-update`, each with a numeric `id`. The
//! service answers each one with `pomodoro-reply` (the same `id`, and `state` or `error`), and
//! sends `pomodoro-state` on every change and `pomodoro-completed` when a phase runs out.
//! It never goes through the HTTP API, which has no authentication.

use std::future::Future;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt, Lines};
use tokio::sync::broadcast::error::RecvError;

use super::service::{Completion, Event, PomodoroService};
use super::timer::{State, parse_command};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Request {
    PomodoroDispatch {
        id: u64,
        /// Anything that isn't a valid command leaves the timer as it is.
        #[serde(default)]
        command: Value,
    },
    PomodoroUpdateSettings {
        id: u64,
        #[serde(default)]
        patch: Value,
    },
    PomodoroPreserveUpdate {
        id: u64,
    },
    PomodoroCancelUpdate {
        id: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Message {
    PomodoroReply {
        id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<State>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    PomodoroState {
        state: State,
    },
    PomodoroCompleted(Completion),
}

impl Message {
    /// The message as one line, newline included.
    pub fn line(&self) -> String {
        let mut line = serde_json::to_string(self).unwrap_or_default();
        line.push('\n');
        line
    }
}

impl From<Event> for Message {
    fn from(event: Event) -> Self {
        match event {
            Event::State(state) => Self::PomodoroState { state },
            Event::Completed(completion) => Self::PomodoroCompleted(completion),
        }
    }
}

/// Runs `request` and builds its `pomodoro-reply`.
pub async fn answer(service: &PomodoroService, request: Request) -> Message {
    let (id, result) = match request {
        Request::PomodoroDispatch { id, command } => match parse_command(&command) {
            Some(command) => (id, service.dispatch(command).await),
            None => (id, Ok(service.state())),
        },
        Request::PomodoroUpdateSettings { id, patch } => (id, service.update_settings(patch).await),
        Request::PomodoroPreserveUpdate { id } => (id, service.preserve_for_update().await),
        Request::PomodoroCancelUpdate { id } => (id, service.cancel_update().await),
    };
    match result {
        Ok(state) => Message::PomodoroReply { id, state: Some(state), error: None },
        Err(error) => Message::PomodoroReply { id, state: None, error: Some(error.to_string()) },
    }
}

/// Serves one peer until its lines end, writing fails or `shutdown` resolves: sends the
/// current state first, answers every request and forwards every change. Lines that are
/// not requests go to `other`.
pub async fn serve<R, W>(
    lines: &mut Lines<R>,
    output: &mut W,
    service: &PomodoroService,
    shutdown: impl Future<Output = ()>,
    mut other: impl FnMut(&str),
) where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut events = service.subscribe();
    let mut next = Some(Message::PomodoroState { state: service.state() });
    let mut listening = true;
    tokio::pin!(shutdown);
    loop {
        if let Some(message) = next.take()
            && let Err(error) = write(output, &message).await
        {
            tracing::warn!(%error, "writing to the control channel failed");
            break;
        }
        next = tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => match serde_json::from_str::<Request>(&line) {
                    Ok(request) => Some(answer(service, request).await),
                    Err(_) => {
                        other(&line);
                        None
                    }
                },
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(%error, "reading the control channel failed");
                    break;
                }
            },
            event = events.recv(), if listening => match event {
                Ok(event) => Some(event.into()),
                // A peer that fell behind only needs the latest state.
                Err(RecvError::Lagged(_)) => Some(Message::PomodoroState { state: service.state() }),
                Err(RecvError::Closed) => {
                    listening = false;
                    None
                }
            },
            () = &mut shutdown => break,
        };
    }
}

async fn write<W: AsyncWrite + Unpin>(output: &mut W, message: &Message) -> std::io::Result<()> {
    output.write_all(message.line().as_bytes()).await?;
    output.flush().await
}
