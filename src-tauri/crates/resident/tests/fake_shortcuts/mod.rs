//! A private GlobalShortcuts portal with synchronous replies to exercise the subscription race.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::blocking::{Connection, connection::Builder};
use zbus::message::Header;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str};

const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const GLOBAL: &str = "org.freedesktop.portal.GlobalShortcuts";
const SESSION: &str = "/org/freedesktop/portal/desktop/session/test/capture";
type Properties = HashMap<String, OwnedValue>;
type Shortcuts = Vec<(String, Properties)>;
type Calls = Arc<Mutex<Vec<String>>>;

pub struct FakeShortcuts {
    connection: Connection,
    calls: Calls,
}

struct Registry(Calls);

#[zbus::interface(name = "org.freedesktop.host.portal.Registry")]
impl Registry {
    fn register(&self, app: &str, _options: Properties) {
        self.0.lock().expect("calls").push(format!("register {app}"));
    }
}

struct Portal {
    calls: Calls,
    existing: bool,
    refused: bool,
}

#[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl Portal {
    async fn create_session(
        &self,
        options: Properties,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> OwnedObjectPath {
        self.calls.lock().expect("calls").push("create".into());
        let results = HashMap::from([("session_handle".into(), OwnedValue::from(Str::from(SESSION)))]);
        reply(bus, &header, &options, 0, results).await
    }

    async fn list_shortcuts(
        &self,
        _session: OwnedObjectPath,
        options: Properties,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> OwnedObjectPath {
        self.calls.lock().expect("calls").push("list".into());
        let values = if self.existing { shortcuts("⇧+Ctrl+Space") } else { Vec::new() };
        reply(bus, &header, &options, 0, shortcut_results(values)).await
    }

    async fn bind_shortcuts(
        &self,
        _session: OwnedObjectPath,
        shortcuts_requested: Shortcuts,
        _parent: &str,
        options: Properties,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> OwnedObjectPath {
        let (id, properties) = &shortcuts_requested[0];
        let trigger = <&str>::try_from(properties.get("preferred_trigger").expect("trigger")).expect("text");
        self.calls.lock().expect("calls").push(format!("bind {id} {trigger}"));
        let status = u32::from(self.refused);
        reply(bus, &header, &options, status, shortcut_results(shortcuts("Alt+c"))).await
    }
}

struct Session(Calls);

#[zbus::interface(name = "org.freedesktop.portal.Session")]
impl Session {
    fn close(&self) {
        self.0.lock().expect("calls").push("close".into());
    }
}

async fn reply(
    bus: &zbus::Connection,
    header: &Header<'_>,
    options: &Properties,
    status: u32,
    results: Properties,
) -> OwnedObjectPath {
    let sender = header.sender().expect("sender");
    let peer = sender.as_str().trim_start_matches(':').replace('.', "_");
    let token = <&str>::try_from(options.get("handle_token").expect("handle token")).expect("text");
    let request = OwnedObjectPath::try_from(format!("{PATH}/request/{peer}/{token}")).expect("request path");
    bus.emit_signal(Some(sender.as_str()), &request, "org.freedesktop.portal.Request", "Response", &(status, results))
        .await
        .expect("portal response");
    request
}

fn shortcuts(label: &str) -> Shortcuts {
    vec![("capture".into(), HashMap::from([("trigger_description".into(), OwnedValue::from(Str::from(label)))]))]
}

fn shortcut_results(values: Shortcuts) -> Properties {
    let value = zbus::zvariant::Value::from(values);
    HashMap::from([("shortcuts".into(), value.try_into().expect("shortcuts"))])
}

impl FakeShortcuts {
    pub fn start(address: &str, existing: bool, refused: bool) -> Self {
        let calls = Calls::default();
        let connection = Builder::address(address)
            .expect("address")
            .name(NAME)
            .expect("name")
            .serve_at(PATH, Registry(calls.clone()))
            .expect("registry")
            .serve_at(PATH, Portal { calls: calls.clone(), existing, refused })
            .expect("shortcuts")
            .serve_at(SESSION, Session(calls.clone()))
            .expect("session")
            .build()
            .expect("connection");
        Self { connection, calls }
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls").clone()
    }

    pub fn changed(&self, label: &str) {
        let session = OwnedObjectPath::try_from(SESSION).expect("session");
        self.connection
            .emit_signal(None::<&str>, PATH, GLOBAL, "ShortcutsChanged", &(session, shortcuts(label)))
            .expect("shortcut change");
    }

    pub fn activate(&self, id: &str) {
        let session = OwnedObjectPath::try_from(SESSION).expect("session");
        let options = HashMap::from([("activation_token", OwnedValue::from(Str::from("test-token")))]);
        self.connection
            .emit_signal(None::<&str>, PATH, GLOBAL, "Activated", &(session, id, 0u64, options))
            .expect("shortcut activation");
    }
}
