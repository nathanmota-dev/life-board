//! Rust-only: the `life-board-api` binary follows the sidecar contract (one
//! key line on stdin, one ready line on stdout, exit when stdin closes).

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use life_board_api::server::{ReadyMessage, SidecarEnv};
use serde_json::{Value, json};

use crate::common::{TEST_DIR_PREFIX, list_dir, temp_dir};

fn sidecar(vars: &[(&str, &str)]) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_life-board-api"));
    command.env_remove("LIFE_BOARD_DATA_DIR").env_remove("LIFE_BOARD_HOST").env_remove("LIFE_BOARD_PORT");
    for (key, value) in vars {
        command.env(key, value);
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap()
}

fn key_line(key: &[u8]) -> String {
    format!("{}\n", json!({ "type": "secret-key", "key": STANDARD.encode(key), "resetSecrets": false }))
}

/// Waits for the process to exit by itself, killing it after `timeout`.
fn wait_for_exit(child: &mut Child, timeout: Duration) -> std::process::ExitStatus {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if started.elapsed() > timeout {
            child.kill().unwrap();
            panic!("the sidecar did not exit within {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every stdout line, read on a thread so the test can wait with a timeout.
fn stdout_lines(child: &mut Child) -> std::sync::mpsc::Receiver<String> {
    let stdout = child.stdout.take().unwrap();
    let (sender, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if sender.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    lines
}

fn next_message(lines: &std::sync::mpsc::Receiver<String>) -> Value {
    serde_json::from_str(&lines.recv_timeout(Duration::from_secs(20)).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_the_key_on_stdin_prints_the_ready_line_and_exits_when_stdin_closes() {
    let root = temp_dir(TEST_DIR_PREFIX);
    let data_dir = root.path().join("data");
    let mut child = sidecar(&[("LIFE_BOARD_DATA_DIR", data_dir.to_str().unwrap())]);
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(key_line(&[9; 32]).as_bytes()).unwrap();
    stdin.flush().unwrap();

    let lines = stdout_lines(&mut child);
    let line = tokio::task::block_in_place(|| lines.recv_timeout(Duration::from_secs(20)).unwrap());
    let ready: ReadyMessage = serde_json::from_str(line.trim()).unwrap();
    assert!(ready.url.starts_with("http://127.0.0.1:"), "{}", ready.url);
    assert_eq!(serde_json::from_str::<Value>(line.trim()).unwrap()["type"], "ready");

    let health: Value = reqwest::get(format!("{}/api/health", ready.url)).await.unwrap().json().await.unwrap();
    assert_eq!(health["ok"], true);
    assert!(list_dir(&data_dir).contains(&"life-board.db".to_owned()));

    // The first pomodoro state follows `ready`; an unknown line is ignored and a request gets its reply.
    let first = tokio::task::block_in_place(|| next_message(&lines));
    assert_eq!((first["type"].as_str(), first["state"]["status"].as_str()), (Some("pomodoro-state"), Some("idle")));
    let dispatch = json!({ "type": "pomodoro-dispatch", "id": 7, "command": { "type": "start" } });
    stdin.write_all(format!("not json\n{dispatch}\n").as_bytes()).unwrap();
    stdin.flush().unwrap();
    let reply = tokio::task::block_in_place(|| next_message(&lines));
    assert_eq!((reply["type"].as_str(), reply["id"].as_u64()), (Some("pomodoro-reply"), Some(7)));
    assert_eq!(reply["state"]["status"], "running");
    assert!(list_dir(&data_dir).contains(&"pomodoro.json".to_owned()));

    drop(stdin);
    let status = tokio::task::spawn_blocking(move || wait_for_exit(&mut child, Duration::from_secs(10))).await.unwrap();
    assert!(status.success(), "{status}");
}

#[test]
fn exits_with_an_error_without_a_data_dir_or_a_valid_key() {
    let root = temp_dir(TEST_DIR_PREFIX);
    let data_dir = root.path().join("data");
    let cases: [(&[(&str, &str)], String); 3] = [
        (&[], key_line(&[9; 32])),
        (&[("LIFE_BOARD_DATA_DIR", data_dir.to_str().unwrap())], key_line(&[9; 31])),
        (&[("LIFE_BOARD_DATA_DIR", data_dir.to_str().unwrap())], "not json\n".to_owned()),
    ];
    for (vars, line) in cases {
        let mut child = sidecar(vars);
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(line.as_bytes());
        drop(stdin);
        let status = wait_for_exit(&mut child, Duration::from_secs(10));
        assert!(!status.success(), "{vars:?} {line:?} exited with {status}");
    }
}

#[test]
fn reads_the_data_dir_host_and_port_from_the_environment() {
    let vars =
        |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<Vec<_>>();

    let env = SidecarEnv::from_vars(vars(&[
        ("LIFE_BOARD_DATA_DIR", "/tmp/profile"),
        ("LIFE_BOARD_HOST", "0.0.0.0"),
        ("LIFE_BOARD_PORT", "4321"),
    ]))
    .unwrap();
    assert_eq!(env.data_dir, std::path::PathBuf::from("/tmp/profile"));
    assert_eq!((env.host.as_deref(), env.port), (Some("0.0.0.0"), Some(4321)));

    let defaults =
        SidecarEnv::from_vars(vars(&[("LIFE_BOARD_DATA_DIR", "/tmp/profile"), ("LIFE_BOARD_PORT", "")])).unwrap();
    assert_eq!((defaults.host, defaults.port), (None, None));
    assert!(SidecarEnv::from_vars(vars(&[])).is_err());
    assert!(SidecarEnv::from_vars(vars(&[("LIFE_BOARD_DATA_DIR", "/p"), ("LIFE_BOARD_PORT", "99999")])).is_err());
}

mod pomodoro {
    //! The pomodoro messages, served over an in-memory pipe.

    use std::sync::{Arc, Mutex};

    use life_board_api::services::pomodoro::protocol::{Message, serve};
    use life_board_api::services::pomodoro::service::UPDATE_FILE;
    use life_board_api::services::pomodoro::timer::{Phase, Status};
    use life_board_api::services::pomodoro::{Completion, PomodoroService};
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
    use tokio::task::JoinHandle;

    use crate::common::{TEST_DIR_PREFIX, temp_dir};

    struct Peer {
        input: DuplexStream,
        output: Lines<BufReader<DuplexStream>>,
        others: Arc<Mutex<Vec<String>>>,
        served: JoinHandle<()>,
    }

    impl Peer {
        fn new(service: &PomodoroService) -> Self {
            let (input, service_input) = tokio::io::duplex(4096);
            let (mut service_output, output) = tokio::io::duplex(65536);
            let others = Arc::new(Mutex::new(Vec::new()));
            let service = service.clone();
            let seen = others.clone();
            let served = tokio::spawn(async move {
                let mut lines = BufReader::new(service_input).lines();
                let other = move |line: &str| seen.lock().unwrap().push(line.to_owned());
                serve(&mut lines, &mut service_output, &service, std::future::pending(), other).await;
            });
            Self { input, output: BufReader::new(output).lines(), others, served }
        }

        async fn send(&mut self, message: Value) {
            self.input.write_all(format!("{message}\n").as_bytes()).await.unwrap();
        }

        async fn next(&mut self) -> Value {
            let line = self.output.next_line().await.unwrap().unwrap();
            serde_json::from_str(&line).unwrap()
        }

        /// The next reply, skipping the state changes sent before it.
        async fn reply(&mut self, id: u64) -> Value {
            loop {
                let message = self.next().await;
                if message["type"] == "pomodoro-reply" {
                    assert_eq!(message["id"], id);
                    return message;
                }
            }
        }
    }

    #[tokio::test]
    async fn answers_each_request_with_its_id_and_broadcasts_changes() {
        let dir = temp_dir(TEST_DIR_PREFIX);
        let service = PomodoroService::start(dir.path());
        let mut peer = Peer::new(&service);
        let first = peer.next().await;
        assert_eq!((first["type"].as_str(), first["state"]["status"].as_str()), (Some("pomodoro-state"), Some("idle")));

        peer.send(json!({ "type": "pomodoro-dispatch", "id": 1, "command": { "type": "start" } })).await;
        let reply = peer.next().await;
        assert_eq!((reply["id"].as_u64(), reply["state"]["status"].as_str()), (Some(1), Some("running")));
        assert!(reply.get("error").is_none());
        let change = peer.next().await;
        assert_eq!(
            (change["type"].as_str(), change["state"]["status"].as_str()),
            (Some("pomodoro-state"), Some("running"))
        );

        // An invalid or missing command leaves the timer as it is, but still gets its reply.
        for (id, request) in [
            (2, json!({ "type": "pomodoro-dispatch", "id": 2, "command": { "type": "explode" } })),
            (3, json!({ "type": "pomodoro-dispatch", "id": 3 })),
        ] {
            peer.send(request).await;
            assert_eq!(peer.reply(id).await["state"]["status"], "running");
        }

        peer.send(json!({ "type": "pomodoro-update-settings", "id": 4, "patch": { "dailyGoal": 99 } })).await;
        assert_eq!(peer.reply(4).await["state"]["settings"]["dailyGoal"], 24);

        peer.send(json!({ "type": "pomodoro-preserve-update", "id": 5 })).await;
        assert_eq!(peer.reply(5).await["state"]["status"], "running");
        assert!(dir.path().join(UPDATE_FILE).exists());
        peer.send(json!({ "type": "pomodoro-cancel-update", "id": 6 })).await;
        assert_eq!(peer.reply(6).await["state"]["status"], "running");
        assert!(!dir.path().join(UPDATE_FILE).exists());
        assert_eq!(service.state().status, Status::Running);
    }

    #[tokio::test]
    async fn replies_with_an_error_when_the_snapshot_cannot_be_written() {
        let root = temp_dir(TEST_DIR_PREFIX);
        let service = PomodoroService::start(root.path().join("missing"));
        let mut peer = Peer::new(&service);
        peer.next().await;
        peer.send(json!({ "type": "pomodoro-preserve-update", "id": 9 })).await;
        let reply = peer.reply(9).await;
        assert!(reply["error"].as_str().unwrap().starts_with("storage"), "{reply}");
        assert!(reply.get("state").is_none());
    }

    #[tokio::test]
    async fn passes_on_unknown_and_malformed_lines_and_stops_when_the_input_closes() {
        let dir = temp_dir(TEST_DIR_PREFIX);
        let service = PomodoroService::start(dir.path());
        let mut peer = Peer::new(&service);
        peer.next().await;
        peer.input
            .write_all(b"not json\n{\"type\":\"pomodoro-explode\",\"id\":1}\n{\"type\":\"pomodoro-dispatch\"}\n")
            .await
            .unwrap();
        peer.send(json!({ "type": "pomodoro-dispatch", "id": 2, "command": { "type": "skip" } })).await;
        assert_eq!(peer.reply(2).await["state"]["cycle"], 1);
        assert_eq!(
            *peer.others.lock().unwrap(),
            ["not json", r#"{"type":"pomodoro-explode","id":1}"#, r#"{"type":"pomodoro-dispatch"}"#]
        );
        drop(peer.input);
        peer.served.await.unwrap();
    }

    #[tokio::test]
    async fn stops_on_shutdown_and_when_the_peer_stops_reading() {
        let dir = temp_dir(TEST_DIR_PREFIX);
        let service = PomodoroService::start(dir.path());
        let (_input, service_input) = tokio::io::duplex(64);
        let mut lines = BufReader::new(service_input).lines();
        let mut output = Vec::new();
        serve(&mut lines, &mut output, &service, std::future::ready(()), |_| {}).await;
        assert!(String::from_utf8(output).unwrap().starts_with(r#"{"type":"pomodoro-state""#));

        let (service_output, reader) = tokio::io::duplex(64);
        drop(reader);
        let mut service_output = service_output;
        serve(&mut lines, &mut service_output, &service, std::future::pending(), |_| {}).await;
    }

    #[tokio::test]
    async fn stops_listening_when_the_service_stops() {
        let dir = temp_dir(TEST_DIR_PREFIX);
        let service = PomodoroService::start(dir.path());
        let mut peer = Peer::new(&service);
        peer.next().await;
        service.stop();
        peer.send(json!({ "type": "pomodoro-dispatch", "id": 3, "command": { "type": "start" } })).await;
        assert_eq!(peer.reply(3).await["error"], "the pomodoro service stopped");
    }

    #[tokio::test(start_paused = true)]
    async fn forwards_a_completed_phase_after_its_new_state() {
        let dir = temp_dir(TEST_DIR_PREFIX);
        let time = Arc::new(std::sync::atomic::AtomicI64::new(0));
        let clock = time.clone();
        let service = PomodoroService::start_with_clock(
            dir.path(),
            Arc::new(move || clock.load(std::sync::atomic::Ordering::SeqCst)),
        );
        let mut peer = Peer::new(&service);
        peer.next().await;
        peer.send(json!({ "type": "pomodoro-dispatch", "id": 1, "command": { "type": "start" } })).await;
        peer.reply(1).await;
        assert_eq!(peer.next().await["state"]["status"], "running");
        time.store(25 * 60_000, std::sync::atomic::Ordering::SeqCst);
        let state = peer.next().await;
        assert_eq!(
            (state["type"].as_str(), state["state"]["today"]["sessions"].as_i64()),
            (Some("pomodoro-state"), Some(1))
        );
        assert_eq!(
            peer.next().await,
            json!({ "type": "pomodoro-completed", "phase": "focus", "next": "focus", "sound": true })
        );
    }

    #[test]
    fn writes_one_line_per_message() {
        let completed =
            Message::PomodoroCompleted(Completion { phase: Phase::Focus, next: Phase::LongBreak, sound: false });
        assert_eq!(
            completed.line(),
            "{\"type\":\"pomodoro-completed\",\"phase\":\"focus\",\"next\":\"longBreak\",\"sound\":false}\n"
        );
        let error = Message::PomodoroReply { id: 4, state: None, error: Some("storage: denied".into()) };
        assert_eq!(error.line(), "{\"type\":\"pomodoro-reply\",\"id\":4,\"error\":\"storage: denied\"}\n");
    }
}
