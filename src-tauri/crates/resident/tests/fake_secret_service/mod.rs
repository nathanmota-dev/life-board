//! A Secret Service on the test's private bus. Items live in memory; while `locked`, unlocking
//! goes through a prompt that the test can make the user dismiss.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const ROOT: &str = "/org/freedesktop/secrets";
const COLLECTION: &str = "/org/freedesktop/secrets/collection/login";
const SESSION: &str = "/org/freedesktop/secrets/session/1";
const PROMPT: &str = "/org/freedesktop/secrets/prompt/1";
const ATTRIBUTES: &str = "org.freedesktop.Secret.Item.Attributes";

type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

#[derive(Clone, Debug)]
pub struct Item {
    pub path: String,
    pub attributes: HashMap<String, String>,
    pub secret: Vec<u8>,
}

#[derive(Default)]
pub struct Store {
    pub items: Vec<Item>,
    pub locked: bool,
    /// The user closes the unlock prompt.
    pub dismiss: bool,
    /// Creating, deleting, closing a session and prompting all fail.
    pub broken: bool,
    pub prompts: usize,
    pub reads: usize,
    created: usize,
}

type Shared = Arc<Mutex<Store>>;

fn path(text: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text).expect("object path")
}

fn locked(store: &Shared) -> MutexGuard<'_, Store> {
    store.lock().expect("store")
}

struct Service(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    fn open_session(&self, algorithm: &str, _input: OwnedValue) -> zbus::fdo::Result<(OwnedValue, OwnedObjectPath)> {
        if algorithm != "plain" {
            return Err(zbus::fdo::Error::NotSupported(algorithm.to_owned()));
        }
        Ok((OwnedValue::from(0u8), path(SESSION)))
    }

    fn search_items(&self, attributes: HashMap<String, String>) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let store = locked(&self.0);
        let found = store
            .items
            .iter()
            .filter(|item| attributes.iter().all(|(name, value)| item.attributes.get(name) == Some(value)))
            .map(|item| path(&item.path))
            .collect();
        if store.locked { (Vec::new(), found) } else { (found, Vec::new()) }
    }

    fn unlock(&self, objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        if locked(&self.0).locked { (Vec::new(), path(PROMPT)) } else { (objects, path("/")) }
    }

    fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
    ) -> zbus::fdo::Result<HashMap<OwnedObjectPath, Secret>> {
        let mut store = locked(&self.0);
        if store.locked {
            return Err(zbus::fdo::Error::AccessDenied("locked".to_owned()));
        }
        store.reads += 1;
        let secret = |item: &Item| (session.clone(), Vec::new(), item.secret.clone(), "text/plain".to_owned());
        Ok(items
            .into_iter()
            .filter_map(|wanted| {
                let item = store.items.iter().find(|item| item.path == wanted.as_str())?;
                Some((wanted, secret(item)))
            })
            .collect())
    }

    fn read_alias(&self, name: &str) -> OwnedObjectPath {
        path(if name == "default" { COLLECTION } else { "/" })
    }
}

struct Collection(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    async fn create_item(
        &self,
        properties: HashMap<String, OwnedValue>,
        secret: Secret,
        replace: bool,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> zbus::fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
        let attributes = properties
            .get(ATTRIBUTES)
            .and_then(|value| HashMap::<String, String>::try_from(value.try_clone().ok()?).ok())
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("attributes".to_owned()))?;
        let item = {
            let mut store = locked(&self.0);
            if store.locked || store.broken {
                return Err(zbus::fdo::Error::AccessDenied("locked".to_owned()));
            }
            if replace {
                store.items.retain(|item| item.attributes != attributes);
            }
            store.created += 1;
            let item = format!("{COLLECTION}/{}", store.created);
            store.items.push(Item { path: item.clone(), attributes, secret: secret.2 });
            item
        };
        // Adding an object while a call holds the object server would deadlock.
        let (connection, object) = (connection.clone(), ItemObject(self.0.clone(), item.clone()));
        let served = item.clone();
        tokio::spawn(async move { connection.object_server().at(served.as_str(), object).await });
        Ok((path(&item), path("/")))
    }
}

struct ItemObject(Shared, String);

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl ItemObject {
    fn delete(&self) -> zbus::fdo::Result<OwnedObjectPath> {
        let mut store = locked(&self.0);
        if store.broken {
            return Err(zbus::fdo::Error::Failed("broken".to_owned()));
        }
        store.items.retain(|item| item.path != self.1);
        Ok(path("/"))
    }
}

struct Session(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Session")]
impl Session {
    fn close(&self) -> zbus::fdo::Result<()> {
        if locked(&self.0).broken { Err(zbus::fdo::Error::Failed("broken".to_owned())) } else { Ok(()) }
    }
}

struct Prompt(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(
        &self,
        _window_id: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let dismissed = {
            let mut store = locked(&self.0);
            if store.broken {
                return Err(zbus::fdo::Error::Failed("broken".to_owned()));
            }
            store.prompts += 1;
            store.locked = store.dismiss;
            store.dismiss
        };
        Self::completed(&emitter, dismissed, Value::from("")).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn completed(emitter: &SignalEmitter<'_>, dismissed: bool, result: Value<'_>) -> zbus::Result<()>;
}

/// Serves until dropped, on a runtime of its own.
pub struct FakeSecretService {
    store: Shared,
    connection: Option<zbus::Connection>,
    runtime: tokio::runtime::Runtime,
}

impl FakeSecretService {
    pub fn start(address: &str) -> Self {
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("runtime");
        let store = Shared::default();
        let connection = runtime
            .block_on(async {
                zbus::connection::Builder::address(address)?
                    .name("org.freedesktop.secrets")?
                    .serve_at(ROOT, Service(store.clone()))?
                    .serve_at(COLLECTION, Collection(store.clone()))?
                    .serve_at(SESSION, Session(store.clone()))?
                    .serve_at(PROMPT, Prompt(store.clone()))?
                    .build()
                    .await
            })
            .expect("fake Secret Service");
        Self { store, connection: Some(connection), runtime }
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        locked(&self.store)
    }
}

impl Drop for FakeSecretService {
    fn drop(&mut self) {
        let connection = self.connection.take();
        self.runtime.block_on(async move { drop(connection) });
    }
}
