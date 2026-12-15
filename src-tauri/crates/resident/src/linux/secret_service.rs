//! The keyring item through the Secret Service D-Bus API (gnome-keyring, KWallet, KeePassXC).
//!
//! Uses the `plain` session, so the copy crosses the session bus like Chromium's own key does
//! when the keyring hands it to Electron: only the user's own programs can see either.

use std::collections::HashMap;

use futures_lite::StreamExt;
use serde::{Deserialize, Serialize};
use zbus::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Type, Value};
use zeroize::{Zeroize, Zeroizing};

use super::secret_key::{Attributes, Keyring, KeyringError};

const DEFAULT_COLLECTION: &str = "default";
const CONTENT_TYPE: &str = "application/octet-stream";

#[zbus::proxy(
    interface = "org.freedesktop.Secret.Service",
    default_service = "org.freedesktop.secrets",
    default_path = "/org/freedesktop/secrets",
    gen_blocking = false
)]
trait Service {
    fn open_session(&self, algorithm: &str, input: &Value<'_>) -> zbus::Result<(OwnedValue, OwnedObjectPath)>;
    fn search_items(
        &self,
        attributes: &HashMap<&str, &str>,
    ) -> zbus::Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>)>;
    fn unlock(&self, objects: &[OwnedObjectPath]) -> zbus::Result<(Vec<OwnedObjectPath>, OwnedObjectPath)>;
    fn get_secrets(
        &self,
        items: &[OwnedObjectPath],
        session: &OwnedObjectPath,
    ) -> zbus::Result<HashMap<OwnedObjectPath, Secret>>;
    fn read_alias(&self, name: &str) -> zbus::Result<OwnedObjectPath>;
}

#[zbus::proxy(
    interface = "org.freedesktop.Secret.Collection",
    default_service = "org.freedesktop.secrets",
    gen_blocking = false
)]
trait Collection {
    fn create_item(
        &self,
        properties: HashMap<&str, Value<'_>>,
        secret: &Secret,
        replace: bool,
    ) -> zbus::Result<(OwnedObjectPath, OwnedObjectPath)>;
}

#[zbus::proxy(
    interface = "org.freedesktop.Secret.Item",
    default_service = "org.freedesktop.secrets",
    gen_blocking = false
)]
trait Item {
    fn delete(&self) -> zbus::Result<OwnedObjectPath>;
}

#[zbus::proxy(
    interface = "org.freedesktop.Secret.Session",
    default_service = "org.freedesktop.secrets",
    gen_blocking = false
)]
trait Session {
    fn close(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.Secret.Prompt",
    default_service = "org.freedesktop.secrets",
    gen_blocking = false
)]
trait Prompt {
    fn prompt(&self, window_id: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    fn completed(&self, dismissed: bool, result: Value<'_>) -> zbus::Result<()>;
}

/// The spec's `(oayays)`. The value is wiped when dropped.
#[derive(Serialize, Deserialize, Type)]
struct Secret {
    session: OwnedObjectPath,
    parameters: Vec<u8>,
    value: Vec<u8>,
    content_type: String,
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

/// `None` when there is no session bus: every call then fails and the key comes from Electron.
pub struct SecretService {
    connection: Option<Connection>,
}

impl SecretService {
    pub fn new(connection: Option<Connection>) -> Self {
        Self { connection }
    }

    fn connection(&self) -> zbus::Result<&Connection> {
        self.connection.as_ref().ok_or_else(|| zbus::Error::Failure("no session bus".to_owned()))
    }

    async fn service(&self) -> zbus::Result<ServiceProxy<'_>> {
        ServiceProxy::new(self.connection()?).await
    }

    async fn open_session(&self, service: &ServiceProxy<'_>) -> zbus::Result<OwnedObjectPath> {
        Ok(service.open_session("plain", &Value::from("")).await?.1)
    }

    async fn close_session(&self, session: OwnedObjectPath) {
        let closed = async { SessionProxy::builder(self.connection()?).path(session)?.build().await?.close().await };
        if let Err(error) = closed.await {
            tracing::debug!("closing the keyring session failed: {error}");
        }
    }

    /// Unlocks `objects`, showing the keyring's own prompt when it asks for one.
    async fn unlock(&self, service: &ServiceProxy<'_>, objects: &[OwnedObjectPath]) -> Result<(), KeyringError> {
        let (_, prompt) = service.unlock(objects).await?;
        self.prompt(prompt).await
    }

    /// Waits for the prompt at `path`, if any. A dismissed prompt is an error.
    async fn prompt(&self, path: OwnedObjectPath) -> Result<(), KeyringError> {
        if path.as_str() == "/" {
            return Ok(());
        }
        let prompt = PromptProxy::builder(self.connection()?).path(path)?.build().await?;
        let mut completed = prompt.receive_completed().await?;
        prompt.prompt("").await?;
        let signal = completed.next().await.ok_or("the keyring prompt went away")?;
        if signal.args()?.dismissed {
            return Err("the keyring prompt was dismissed".into());
        }
        Ok(())
    }

    async fn search(
        &self,
        service: &ServiceProxy<'_>,
        attributes: &Attributes,
    ) -> Result<Vec<OwnedObjectPath>, KeyringError> {
        let query: HashMap<&str, &str> = attributes.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let (mut items, locked) = service.search_items(&query).await?;
        if !locked.is_empty() {
            self.unlock(service, &locked).await?;
            items.extend(locked);
        }
        Ok(items)
    }
}

impl Keyring for SecretService {
    async fn find(&self, attributes: &Attributes) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError> {
        let service = self.service().await?;
        let Some(item) = self.search(&service, attributes).await?.into_iter().next() else { return Ok(None) };
        let session = self.open_session(&service).await?;
        let secrets = service.get_secrets(std::slice::from_ref(&item), &session).await;
        self.close_session(session).await;
        Ok(secrets?.get_mut(&item).map(|secret| Zeroizing::new(std::mem::take(&mut secret.value))))
    }

    async fn save(&self, attributes: &Attributes, label: &str, secret: &[u8]) -> Result<(), KeyringError> {
        let service = self.service().await?;
        let collection = service.read_alias(DEFAULT_COLLECTION).await?;
        if collection.as_str() == "/" {
            return Err("the keyring has no default collection".into());
        }
        self.unlock(&service, std::slice::from_ref(&collection)).await?;
        let session = self.open_session(&service).await?;
        let item_attributes: HashMap<&str, &str> =
            attributes.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let properties = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from(label)),
            ("org.freedesktop.Secret.Item.Attributes", Value::from(item_attributes)),
        ]);
        let secret = Secret {
            session: session.clone(),
            parameters: Vec::new(),
            value: secret.to_vec(),
            content_type: CONTENT_TYPE.to_owned(),
        };
        let created = async {
            CollectionProxy::builder(self.connection()?)
                .path(collection)?
                .build()
                .await?
                .create_item(properties, &secret, true)
                .await
        };
        let created = created.await;
        self.close_session(session).await;
        self.prompt(created?.1).await
    }

    async fn delete(&self, attributes: &Attributes) -> Result<(), KeyringError> {
        let service = self.service().await?;
        for item in self.search(&service, attributes).await? {
            let prompt = ItemProxy::builder(self.connection()?).path(item)?.build().await?.delete().await?;
            self.prompt(prompt).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::linux::secret_key::attributes;

    #[tokio::test]
    async fn fails_every_call_without_a_session_bus() {
        let keyring = SecretService::new(None);
        let attributes = attributes(Path::new("/profile"));
        let error = keyring.find(&attributes).await.expect_err("no bus");
        assert!(error.to_string().contains("no session bus"), "{error}");
        assert!(keyring.save(&attributes, "label", &[1; 64]).await.is_err());
        assert!(keyring.delete(&attributes).await.is_err());
    }
}
