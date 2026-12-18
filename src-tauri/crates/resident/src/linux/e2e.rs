//! Test-only control channel for the Playwright resident suite (`--features e2e`).
//! Listens on a private Unix domain socket (`LIFE_BOARD_E2E_CONTROL`) and exposes tray menu
//! inspection/clicks, recorded notifications, shortcut triggers and clock ticks. Never packaged.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};

use super::notification::Notification;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Command {
    Status,
    MenuClick { label: String },
    NotificationClick { id: u32 },
    ShortcutTrigger,
    ClockAdvance,
    Restart,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuSnapshot {
    pub label: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedNotification {
    pub id: u32,
    pub title: String,
    pub body: String,
    pub route: Option<String>,
    pub silent: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusSnapshot {
    pub ok: bool,
    pub api_url: String,
    pub window_pid: Option<u32>,
    pub window_generation: u64,
    pub shortcut: Option<String>,
    pub menu: Vec<MenuSnapshot>,
    pub notifications: Vec<RecordedNotification>,
}

#[derive(Debug, Serialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Reply {
    pub fn ok() -> String {
        serde_json::to_string(&Self { ok: true, error: None }).unwrap_or_default()
    }

    pub fn err(message: impl Into<String>) -> String {
        serde_json::to_string(&Self { ok: false, error: Some(message.into()) }).unwrap_or_default()
    }
}

pub struct Request {
    pub command: Command,
    pub reply: oneshot::Sender<String>,
}

pub struct Channel {
    path: PathBuf,
    requests: mpsc::UnboundedReceiver<Request>,
    task: tokio::task::JoinHandle<()>,
    api_url: String,
    notifications: Vec<RecordedNotification>,
    next_id: u32,
}

impl Channel {
    /// Starts the test socket when `LIFE_BOARD_E2E_CONTROL` is set.
    pub fn start_from_env(api_url: String) -> std::io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("LIFE_BOARD_E2E_CONTROL").filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        Self::bind(PathBuf::from(path), api_url).map(Some)
    }

    pub fn bind(path: PathBuf, api_url: String) -> std::io::Result<Self> {
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let (sender, requests) = mpsc::unbounded_channel();
        let task = tokio::spawn(serve(listener, sender));
        Ok(Self { path, requests, task, api_url, notifications: Vec::new(), next_id: 1 })
    }

    pub async fn next(&mut self) -> Option<Request> {
        self.requests.recv().await
    }

    pub fn record_notification(&mut self, notification: &Notification) {
        let id = self.next_id;
        self.next_id += 1;
        self.notifications.push(RecordedNotification {
            id,
            title: notification.title.clone(),
            body: notification.body.clone(),
            route: notification.route.clone(),
            silent: notification.silent,
        });
    }

    pub fn notification_route(&self, id: u32) -> Option<Option<String>> {
        self.notifications.iter().find(|entry| entry.id == id).map(|entry| entry.route.clone())
    }

    pub fn status(
        &self,
        window_pid: Option<u32>,
        window_generation: u64,
        shortcut: Option<String>,
        menu: Vec<MenuSnapshot>,
    ) -> String {
        let snapshot = StatusSnapshot {
            ok: true,
            api_url: self.api_url.clone(),
            window_pid,
            window_generation,
            shortcut,
            menu,
            notifications: self.notifications.clone(),
        };
        serde_json::to_string(&snapshot).unwrap_or_default()
    }

    pub fn close(self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

async fn serve(listener: UnixListener, sender: mpsc::UnboundedSender<Request>) {
    while let Ok((stream, _)) = listener.accept().await {
        let sender = sender.clone();
        tokio::spawn(handle_client(stream, sender));
    }
}

async fn handle_client(stream: UnixStream, sender: mpsc::UnboundedSender<Request>) {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    while matches!(reader.read_line(&mut line).await, Ok(bytes) if bytes > 0) {
        let response = match serde_json::from_str::<Command>(line.trim()) {
            Ok(command) => {
                let (reply_tx, reply_rx) = oneshot::channel();
                if sender.send(Request { command, reply: reply_tx }).is_err() {
                    break;
                }
                reply_rx.await.unwrap_or_else(|_| Reply::err("resident shutting down"))
            }
            Err(error) => Reply::err(format!("invalid command: {error}")),
        };
        line.clear();
        if write_half.write_all(format!("{response}\n").as_bytes()).await.is_err() || write_half.flush().await.is_err()
        {
            break;
        }
    }
}

#[allow(dead_code)]
pub fn remove_socket(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    async fn exchange(socket: &Path, request: &str) -> serde_json::Value {
        let stream = UnixStream::connect(socket).await.expect("connect");
        let (read_half, mut write_half) = stream.into_split();
        write_half.write_all(format!("{request}\n").as_bytes()).await.expect("write");
        write_half.flush().await.expect("flush");
        let mut line = String::new();
        BufReader::new(read_half).read_line(&mut line).await.expect("read");
        serde_json::from_str(&line).expect("json")
    }

    #[tokio::test]
    async fn exchanges_commands_records_notifications_and_cleans_up_socket() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket = dir.path().join("control.sock");
        let mut channel = Channel::bind(socket.clone(), "http://127.0.0.1:4321".into()).expect("bind");
        assert_eq!(std::fs::metadata(&socket).expect("socket").permissions().mode() & 0o777, 0o600);

        let notification = Notification {
            title: "Done".into(),
            body: "Break time".into(),
            route: Some("/pomodoro".into()),
            silent: false,
            sound_file: None,
        };
        channel.record_notification(&notification);
        assert_eq!(channel.notification_route(1), Some(Some("/pomodoro".into())));
        assert_eq!(channel.notification_route(99), None);

        let bad = exchange(&socket, "not-json").await;
        assert_eq!(bad["ok"], false);

        let client = tokio::spawn({
            let socket = socket.clone();
            async move { exchange(&socket, r#"{"type":"status"}"#).await }
        });
        let request = channel.next().await.expect("request");
        assert!(matches!(request.command, Command::Status));
        let snapshot = channel.status(
            Some(999),
            2,
            Some("Ctrl+Shift+Space".into()),
            vec![MenuSnapshot { label: "Start".into(), enabled: true }],
        );
        let _ = request.reply.send(snapshot);
        let response = client.await.expect("client");
        assert_eq!(response["ok"], true);
        assert_eq!(response["apiUrl"], "http://127.0.0.1:4321");
        assert_eq!(response["windowPid"], 999);
        assert_eq!(response["windowGeneration"], 2);
        assert_eq!(response["shortcut"], "Ctrl+Shift+Space");
        assert_eq!(response["menu"][0]["label"], "Start");
        assert_eq!(response["notifications"][0]["title"], "Done");

        channel.close();
        assert!(!socket.exists());
    }
}
