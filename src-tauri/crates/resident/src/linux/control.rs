//! The control channel between the resident process and its window: one JSON object per line
//! over the window's stdin and stdout, like the API's sidecar protocol. It never goes through
//! the HTTP API, which has no authentication.
//!
//! The pomodoro messages are the ones of `life_board_api::services::pomodoro::protocol`. This
//! module adds what only the shell needs: `hello`, the language, notifications, startup
//! settings, opening a window and quitting.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

use life_board_api::services::pomodoro::protocol::Request;

use super::startup::Settings;
use super::updates::{CheckError, History};

/// Bumped when a message changes, so a window from another build is refused. Keep it equal to
/// `RESIDENT_PROTOCOL_VERSION` in `desktop/src/resident.ts`.
pub const PROTOCOL_VERSION: u32 = 2;

/// The longest line read from the window. Longer ones are skipped, not buffered.
pub const MAX_LINE: usize = 64 * 1024;

/// What the window says, apart from the pomodoro requests.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Incoming {
    /// The first line: the version the window was built for.
    Hello {
        version: u32,
    },
    SetLanguage {
        language: String,
    },
    NotificationShow {
        title: String,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        route: Option<String>,
        #[serde(default)]
        silent: bool,
    },
    StartupSettingsGet {
        id: u64,
    },
    StartupSettingsUpdate {
        id: u64,
        #[serde(default)]
        patch: Value,
    },
    UpdatesCheck {
        id: u64,
    },
    Restart {
        id: u64,
    },
    GetShortcut {
        id: u64,
    },
    /// The window got an `open`. One that ends without saying so may never have seen it.
    Opened,
    CaptureOpened,
    CaptureClosed,
    MainWindowOpened,
    /// The window could not take the focus after an `open`.
    FocusRefused,
    /// Quit the whole app, not only the window.
    Quit,
}

/// What the resident process says, apart from the pomodoro messages.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Outgoing {
    #[serde(rename_all = "camelCase")]
    Open {
        #[serde(skip_serializing_if = "Option::is_none")]
        route: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        activation_token: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    OpenCapture {
        #[serde(skip_serializing_if = "Option::is_none")]
        activation_token: Option<String>,
    },
    Shortcut {
        id: u64,
        label: Option<String>,
    },
    /// The answer to a request (it carries its `id`), or the new settings.
    StartupSettings {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        settings: Option<Settings>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    UpdatesChecked {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        history: History,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<CheckError>,
    },
    RestartFailed {
        id: u64,
        error: &'static str,
    },
    Quit,
}

impl Outgoing {
    /// The message as one line, newline included.
    pub fn line(&self) -> String {
        let mut line = serde_json::to_string(self).unwrap_or_default();
        line.push('\n');
        line
    }
}

/// One line of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Pomodoro(Request),
    Control(Incoming),
}

/// Anything that is not a known message is an error for the caller to log and ignore.
pub fn parse(line: &str) -> Result<Line, serde_json::Error> {
    match serde_json::from_str::<Request>(line) {
        Ok(request) => Ok(Line::Pomodoro(request)),
        Err(_) => serde_json::from_str(line).map(Line::Control),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Line(String),
    /// A line over [`MAX_LINE`] bytes, already skipped.
    TooLong,
    End,
}

/// Reads lines of at most `max` bytes without ever holding more than that in memory.
pub async fn read_line<R: AsyncBufRead + Unpin>(reader: &mut R, max: usize) -> std::io::Result<Read> {
    let mut line = Vec::new();
    let mut skipping = false;
    loop {
        let buffer = reader.fill_buf().await?;
        if buffer.is_empty() {
            return Ok(match (skipping, line.is_empty()) {
                (true, _) => Read::TooLong,
                (false, true) => Read::End,
                (false, false) => Read::Line(String::from_utf8_lossy(&line).into_owned()),
            });
        }
        let end = buffer.iter().position(|byte| *byte == b'\n');
        let chunk = &buffer[..end.unwrap_or(buffer.len())];
        if !skipping {
            if line.len() + chunk.len() > max {
                skipping = true;
                line = Vec::new();
            } else {
                line.extend_from_slice(chunk);
            }
        }
        let used = end.map_or(buffer.len(), |end| end + 1);
        reader.consume(used);
        if end.is_some() {
            return Ok(if skipping { Read::TooLong } else { Read::Line(String::from_utf8_lossy(&line).into_owned()) });
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use tokio::io::BufReader;

    use super::*;

    fn incoming(line: &str) -> Incoming {
        match parse(line).expect("a message") {
            Line::Control(message) => message,
            Line::Pomodoro(request) => panic!("{request:?}"),
        }
    }

    #[test]
    fn reads_every_message_of_the_window() {
        assert_eq!(incoming(r#"{"type":"hello","version":2}"#), Incoming::Hello { version: 2 });
        assert_eq!(incoming(r#"{"type":"updates-check","id":7}"#), Incoming::UpdatesCheck { id: 7 });
        assert_eq!(incoming(r#"{"type":"restart","id":8}"#), Incoming::Restart { id: 8 });
        assert_eq!(
            incoming(r#"{"type":"set-language","language":"pt"}"#),
            Incoming::SetLanguage { language: "pt".into() }
        );
        assert_eq!(
            incoming(r#"{"type":"notification-show","title":"T","body":"B","route":"/pomodoro","silent":true}"#),
            Incoming::NotificationShow {
                title: "T".into(),
                body: Some("B".into()),
                route: Some("/pomodoro".into()),
                silent: true
            }
        );
        assert_eq!(
            incoming(r#"{"type":"notification-show","title":"T"}"#),
            Incoming::NotificationShow { title: "T".into(), body: None, route: None, silent: false }
        );
        assert_eq!(incoming(r#"{"type":"startup-settings-get","id":4}"#), Incoming::StartupSettingsGet { id: 4 });
        assert_eq!(
            incoming(r#"{"type":"startup-settings-update","id":5,"patch":{"keepInBackground":true}}"#),
            Incoming::StartupSettingsUpdate { id: 5, patch: serde_json::json!({"keepInBackground": true}) }
        );
        assert_eq!(
            incoming(r#"{"type":"startup-settings-update","id":6}"#),
            Incoming::StartupSettingsUpdate { id: 6, patch: Value::Null }
        );
        assert_eq!(incoming(r#"{"type":"opened"}"#), Incoming::Opened);
        assert_eq!(incoming(r#"{"type":"focus-refused"}"#), Incoming::FocusRefused);
        assert_eq!(incoming(r#"{"type":"quit"}"#), Incoming::Quit);
    }

    #[test]
    fn leaves_the_pomodoro_requests_to_the_timer() {
        let line = r#"{"type":"pomodoro-dispatch","id":2,"command":{"type":"start"}}"#;
        assert!(matches!(parse(line), Ok(Line::Pomodoro(Request::PomodoroDispatch { id: 2, .. }))));
        assert!(matches!(parse(r#"{"type":"pomodoro-cancel-update","id":3}"#), Ok(Line::Pomodoro(_))));
    }

    #[test]
    fn rejects_what_it_does_not_know() {
        for line in [
            "",
            "not json",
            "[]",
            "null",
            r#"{"type":"unknown"}"#,
            r#"{"type":"hello"}"#,
            r#"{"type":"hello","version":"1"}"#,
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn writes_every_message_to_the_window() {
        let open = Outgoing::Open { route: Some("/pomodoro".into()), activation_token: Some("token".into()) };
        assert_eq!(open.line(), "{\"type\":\"open\",\"route\":\"/pomodoro\",\"activationToken\":\"token\"}\n");
        assert_eq!(Outgoing::Open { route: None, activation_token: None }.line(), "{\"type\":\"open\"}\n");
        assert_eq!(Outgoing::Quit.line(), "{\"type\":\"quit\"}\n");
        let settings = Settings { start_on_login: true, keep_in_background: false };
        let answer = Outgoing::StartupSettings { id: Some(3), settings: Some(settings), error: None };
        assert_eq!(
            answer.line(),
            "{\"type\":\"startup-settings\",\"id\":3,\"settings\":{\"startOnLogin\":true,\"keepInBackground\":false}}\n"
        );
        let failed = Outgoing::StartupSettings { id: Some(3), settings: None, error: Some("no".into()) };
        assert_eq!(failed.line(), "{\"type\":\"startup-settings\",\"id\":3,\"error\":\"no\"}\n");
    }

    async fn read_all(input: &[u8], max: usize) -> Vec<Read> {
        let mut reader = BufReader::with_capacity(4, input);
        let mut reads = Vec::new();
        loop {
            match read_line(&mut reader, max).await.expect("read") {
                Read::End => return reads,
                read => reads.push(read),
            }
        }
    }

    #[tokio::test]
    async fn reads_lines_and_skips_the_ones_over_the_limit() {
        let line = |text: &str| Read::Line(text.to_owned());
        assert_eq!(read_all(b"one\ntwo\n", 8).await, [line("one"), line("two")]);
        assert_eq!(read_all(b"last without newline", 32).await, [line("last without newline")]);
        assert_eq!(read_all(b"\n\n", 8).await, [line(""), line("")]);
        // The limit is a number of bytes in a line; a line of exactly that size is fine.
        assert_eq!(read_all(b"12345678\n123456789\nok\n", 8).await, [line("12345678"), Read::TooLong, line("ok")]);
        // Skipped across several buffer fills, also when the input ends in the middle of it.
        assert_eq!(read_all(b"a very long line indeed\nok\n", 8).await, [Read::TooLong, line("ok")]);
        assert_eq!(read_all(b"ok\na very long line", 8).await, [line("ok"), Read::TooLong]);
        assert_eq!(read_all(b"", 8).await, []);
    }

    #[tokio::test]
    async fn keeps_the_default_limit_above_every_message() {
        let notification =
            format!(r#"{{"type":"notification-show","title":"{}","body":"{}"}}"#, "t".repeat(120), "b".repeat(400));
        assert!(notification.len() < MAX_LINE);
        let input = format!("{notification}\n");
        let reads = read_all(input.as_bytes(), MAX_LINE).await;
        assert_eq!(reads.len(), 1);
        assert!(matches!(&reads[0], Read::Line(line) if matches!(parse(line), Ok(Line::Control(_)))));
    }
}
