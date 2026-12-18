//! The pomodoro service, formerly `desktop/src/pomodoro.ts`: it owns the state, saves
//! `pomodoro.json` on each change, completes phases on time and broadcasts every change.
//! It lives in the API process, so it keeps counting while no window is open.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::DateTime;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use super::timer::{
    self, Command, MINUTE_MS, Phase, State, Status, Today, advance, apply_command, create_state, empty_day, roll_day,
    sanitize_settings,
};
use crate::services::date;

/// Preferences, today's statistics and the cycle. A running timer starts over as idle after a restart.
pub const STATE_FILE: &str = "pomodoro.json";
/// The running or paused timer, written only right before an update restarts the app.
pub const UPDATE_FILE: &str = "pomodoro-update.json";

/// While running, the wall clock is compared this often, so a phase that ended
/// during a suspend completes right after the computer wakes.
const TICK: Duration = Duration::from_secs(1);
/// The longest phase a restored snapshot may hold.
const MAX_SNAPSHOT_MS: f64 = 180.0 * MINUTE_MS as f64;
const EVENTS: usize = 64;

/// Milliseconds since the epoch. Production follows [`crate::clock::now`].
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// A phase that ran out: `next` is the phase that follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Completion {
    pub phase: Phase,
    pub next: Phase,
    pub sound: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    State(State),
    /// Always follows the [`Event::State`] of the phase that started.
    Completed(Completion),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PomodoroError {
    /// The update snapshot could not be written or removed.
    #[error("storage: {0}")]
    Storage(String),
    #[error("the pomodoro service stopped")]
    Stopped,
}

enum Request {
    Dispatch(Command, oneshot::Sender<State>),
    UpdateSettings(Value, oneshot::Sender<State>),
    PreserveUpdate(oneshot::Sender<Result<State, PomodoroError>>),
    CancelUpdate(oneshot::Sender<Result<State, PomodoroError>>),
    #[cfg(feature = "e2e")]
    Tick(oneshot::Sender<State>),
    Stop,
}

/// A handle to the running service; clones share it.
#[derive(Clone)]
pub struct PomodoroService {
    requests: mpsc::UnboundedSender<Request>,
    events: broadcast::Sender<Event>,
    state: watch::Receiver<State>,
}

impl PomodoroService {
    /// Loads the files in `dir` and starts the service on the current Tokio runtime.
    pub fn start(dir: impl Into<PathBuf>) -> Self {
        Self::start_with_clock(dir, Arc::new(|| crate::clock::now().timestamp_millis()))
    }

    pub fn start_with_clock(dir: impl Into<PathBuf>, clock: Clock) -> Self {
        let dir = dir.into();
        let state = load(&dir, clock());
        let (requests, receiver) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel(EVENTS);
        let (watch, state_receiver) = watch::channel(state.clone());
        let actor = Actor { dir, clock, state, events: events.clone(), watch };
        tokio::spawn(actor.run(receiver));
        Self { requests, events, state: state_receiver }
    }

    /// The latest state.
    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    /// Every change from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub async fn dispatch(&self, command: Command) -> Result<State, PomodoroError> {
        self.ask(|reply| Request::Dispatch(command, reply)).await
    }

    /// Merges `patch` over the settings, with the limits of [`timer::sanitize_settings`].
    pub async fn update_settings(&self, patch: Value) -> Result<State, PomodoroError> {
        self.ask(|reply| Request::UpdateSettings(patch, reply)).await
    }

    /// Writes the snapshot that the next start restores. An update must not restart without it.
    pub async fn preserve_for_update(&self) -> Result<State, PomodoroError> {
        self.ask(Request::PreserveUpdate).await?
    }

    /// A failed native handoff must not resume an obsolete timer on an ordinary launch.
    pub async fn cancel_update(&self) -> Result<State, PomodoroError> {
        self.ask(Request::CancelUpdate).await?
    }

    /// Evaluates the timer against the test clock right away.
    #[cfg(feature = "e2e")]
    pub async fn tick(&self) -> Result<State, PomodoroError> {
        self.ask(Request::Tick).await
    }

    /// Stops the service; the files keep the last saved state.
    pub fn stop(&self) {
        let _ = self.requests.send(Request::Stop);
    }

    async fn ask<T>(&self, request: impl FnOnce(oneshot::Sender<T>) -> Request) -> Result<T, PomodoroError> {
        let (reply, answer) = oneshot::channel();
        self.requests.send(request(reply)).map_err(|_| PomodoroError::Stopped)?;
        answer.await.map_err(|_| PomodoroError::Stopped)
    }
}

struct Actor {
    dir: PathBuf,
    clock: Clock,
    state: State,
    events: broadcast::Sender<Event>,
    watch: watch::Sender<State>,
}

impl Actor {
    async fn run(mut self, mut requests: mpsc::UnboundedReceiver<Request>) {
        loop {
            let wait = self.wait();
            tokio::select! {
                request = requests.recv() => match request {
                    Some(Request::Stop) | None => break,
                    Some(request) => self.handle(request).await,
                },
                () = tokio::time::sleep(wait) => self.tick().await,
            }
        }
    }

    /// No tick while idle or paused: only the next local midnight, to start a fresh day.
    fn wait(&self) -> Duration {
        if self.state.status == Status::Running {
            return TICK;
        }
        let now = (self.clock)();
        let midnight = DateTime::from_timestamp_millis(now)
            .and_then(|today| date::from_day_key(&date::to_day_key(date::add_days(today, 1))))
            .map_or(i64::MAX, |midnight| midnight.timestamp_millis());
        Duration::from_millis(u64::try_from(midnight.saturating_sub(now)).unwrap_or(0)).clamp(TICK, 25 * 3_600 * TICK)
    }

    async fn tick(&mut self) {
        let now = (self.clock)();
        if self.state.status == Status::Running && self.state.ends_at.is_some_and(|ends_at| ends_at <= now) {
            let finished = self.state.phase;
            let next = advance(self.state.clone(), now, true);
            let completion = Completion { phase: finished, next: next.phase, sound: next.settings.sound };
            return self.commit(next, Some(completion)).await;
        }
        let rolled = roll_day(self.state.clone(), now);
        if rolled != self.state {
            self.commit(rolled, None).await;
        }
    }

    async fn handle(&mut self, request: Request) {
        let now = (self.clock)();
        match request {
            Request::Dispatch(command, reply) => {
                self.commit(apply_command(roll_day(self.state.clone(), now), command, now), None).await;
                let _ = reply.send(self.state.clone());
            }
            Request::UpdateSettings(patch, reply) => {
                self.commit(timer::update_settings(self.state.clone(), &patch), None).await;
                let _ = reply.send(self.state.clone());
            }
            Request::PreserveUpdate(reply) => {
                self.save().await;
                let snapshot = State { remaining_ms: timer::remaining_at(&self.state, now), ..self.state.clone() };
                let _ = reply.send(write_snapshot(&self.dir, &snapshot).await.map(|()| self.state.clone()));
            }
            Request::CancelUpdate(reply) => {
                let removed = match tokio::fs::remove_file(self.dir.join(UPDATE_FILE)).await {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        Err(PomodoroError::Storage(error.to_string()))
                    }
                    _ => Ok(self.state.clone()),
                };
                let _ = reply.send(removed);
            }
            #[cfg(feature = "e2e")]
            Request::Tick(reply) => {
                self.tick().await;
                let _ = reply.send(self.state.clone());
            }
            Request::Stop => {}
        }
    }

    async fn commit(&mut self, next: State, completion: Option<Completion>) {
        self.state = next;
        self.save().await;
        self.watch.send_replace(self.state.clone());
        let _ = self.events.send(Event::State(self.state.clone()));
        if let Some(completion) = completion {
            let _ = self.events.send(Event::Completed(completion));
        }
    }

    // Only preferences and today's stats persist; a running timer starts over as idle after a restart.
    async fn save(&self) {
        let State { settings, today, cycle, .. } = &self.state;
        let saved = serde_json::to_vec(&Saved { settings, today, cycle: *cycle }).unwrap_or_default();
        if let Err(error) = tokio::fs::write(self.dir.join(STATE_FILE), saved).await {
            tracing::error!("saving the pomodoro failed: {error}");
        }
    }
}

/// `pomodoro.json`, with the keys in the order 1.5.1 writes them.
#[derive(Serialize)]
struct Saved<'a> {
    settings: &'a timer::Settings,
    today: &'a Today,
    cycle: i64,
}

async fn write_snapshot(dir: &Path, snapshot: &State) -> Result<(), PomodoroError> {
    use tokio::io::AsyncWriteExt;

    let storage = |error: std::io::Error| PomodoroError::Storage(error.to_string());
    let json = serde_json::to_vec(snapshot).map_err(|error| PomodoroError::Storage(error.to_string()))?;
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(dir.join(UPDATE_FILE)).await.map_err(storage)?;
    file.write_all(&json).await.map_err(storage)?;
    file.flush().await.map_err(storage)
}

/// Reads `pomodoro.json`, falling back to defaults when it is missing or corrupt, then
/// restores and removes the update snapshot when one is valid.
pub fn load(dir: &Path, now: i64) -> State {
    let saved = std::fs::read(dir.join(STATE_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null);
    let today = saved_today(&saved["today"]).unwrap_or_else(|| empty_day(now));
    let cycle = integer(&saved["cycle"]).filter(|cycle| *cycle >= 0).unwrap_or(0);
    let base = roll_day(create_state(sanitize_settings(&saved["settings"], Default::default()), today, cycle), now);
    take_snapshot(dir).and_then(|snapshot| restore(base.clone(), &snapshot, now)).unwrap_or(base)
}

/// Ordinary launches start idle; only an explicit update writes a snapshot, read once.
fn take_snapshot(dir: &Path) -> Option<Value> {
    let path = dir.join(UPDATE_FILE);
    let bytes = std::fs::read(&path).ok()?;
    if let Err(error) = std::fs::remove_file(&path) {
        tracing::warn!("removing the pomodoro update snapshot failed: {error}");
    }
    serde_json::from_slice(&bytes).ok()
}

fn restore(base: State, snapshot: &Value, now: i64) -> Option<State> {
    let status = serde_json::from_value::<Status>(snapshot["status"].clone()).ok()?;
    let phase = serde_json::from_value::<Phase>(snapshot["phase"].clone()).ok()?;
    let remaining = snapshot["remainingMs"].as_f64().filter(|ms| (0.0..=MAX_SNAPSHOT_MS).contains(ms))?;
    let duration = snapshot["durationMs"].as_f64().filter(|ms| *ms > 0.0 && *ms <= MAX_SNAPSHOT_MS)?;
    let (remaining_ms, duration_ms) = (remaining as i64, duration as i64);
    let ends_at = match status {
        Status::Running => Some(now + remaining_ms),
        Status::Paused => None,
        Status::Idle => return None,
    };
    Some(State { phase, status, duration_ms, remaining_ms, ends_at, ..base })
}

fn saved_today(value: &Value) -> Option<Today> {
    Some(Today {
        day: value["day"].as_str()?.to_owned(),
        sessions: integer(&value["sessions"])?,
        focus_minutes: integer(&value["focusMinutes"])?,
    })
}

/// `Number.isInteger`: `3` and `3.0` are integers, `3.5` is not.
fn integer(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().filter(|number| number.fract() == 0.0 && number.is_finite()).map(|n| n as i64))
}
