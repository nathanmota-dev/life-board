//! A notification service on the test's private bus. It remembers each notification and lets the
//! test click one, the way the desktop shell does: first the activation token, then the action.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use zbus::zvariant::OwnedValue;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

#[derive(Clone, Debug)]
pub struct Call {
    pub id: u32,
    pub summary: String,
    pub body: String,
    pub actions: Vec<String>,
    /// Each hint as text; a flag is `true` or `false`.
    pub hints: HashMap<String, String>,
}

type Shared = Arc<Mutex<Vec<Call>>>;

struct Service(Shared);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Service {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: &str,
        _replaces: u32,
        _icon: &str,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        _timeout: i32,
    ) -> u32 {
        let text = |value: &OwnedValue| {
            String::try_from(value.try_clone().expect("hint"))
                .unwrap_or_else(|_| bool::try_from(value).map(|flag| flag.to_string()).unwrap_or_default())
        };
        let hints = hints.iter().map(|(name, value)| (name.clone(), text(value))).collect();
        let mut calls = self.0.lock().expect("calls");
        let id = u32::try_from(calls.len()).expect("few notifications") + 1;
        calls.push(Call { id, summary, body, actions, hints });
        id
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "sound"]
    }
}

/// Serves until dropped, on a runtime of its own.
pub struct FakeNotifications {
    calls: Shared,
    connection: Option<zbus::Connection>,
    runtime: tokio::runtime::Runtime,
}

impl FakeNotifications {
    pub fn start(address: &str) -> Self {
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("runtime");
        let calls = Shared::default();
        let connection = runtime
            .block_on(async {
                zbus::connection::Builder::address(address)?
                    .name(NAME)?
                    .serve_at(PATH, Service(calls.clone()))?
                    .build()
                    .await
            })
            .expect("fake notification service");
        Self { calls, connection: Some(connection), runtime }
    }

    pub fn calls(&self) -> MutexGuard<'_, Vec<Call>> {
        self.calls.lock().expect("calls")
    }

    /// The user clicks notification `id`; the shell gave `token` to take the focus.
    pub fn click(&self, id: u32, token: &str) {
        // The service records a call before the reply reaches the app. A person needs far longer
        // than that to click, but a test does not, and the click would be for an unknown id.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let connection = self.connection.clone().expect("connection");
        self.runtime.block_on(async move {
            connection.emit_signal(None::<&str>, PATH, NAME, "ActivationToken", &(id, token)).await.expect("token");
            connection.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, "default")).await.expect("click");
        });
    }
}

impl Drop for FakeNotifications {
    fn drop(&mut self) {
        let connection = self.connection.take();
        self.runtime.block_on(async move { drop(connection) });
    }
}
