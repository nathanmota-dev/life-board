use std::collections::HashMap;
use std::time::Duration;

use futures_lite::StreamExt;
use tokio::sync::{mpsc::UnboundedSender, oneshot, watch};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::{Action, Backend, Binding, Language, Result, register};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const SESSION: &str = "org.freedesktop.portal.Session";
const REQUEST: &str = "org.freedesktop.portal.Request";
const APP_ID: &str = "dev.nathanmota.lifeboard";
const CAPTURE: &str = "capture";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

type Options<'a> = HashMap<&'a str, Value<'a>>;
type Properties = HashMap<String, OwnedValue>;
type Shortcuts = Vec<(String, Properties)>;

struct Portal {
    proxy: zbus::Proxy<'static>,
    session: zbus::Proxy<'static>,
}

impl Portal {
    async fn open() -> Result<Self> {
        // Registration applies to the calling bus peer and must precede the first portal call.
        let bus = zbus::Connection::session().await?;
        let registry = zbus::Proxy::new(&bus, DESTINATION, PATH, "org.freedesktop.host.portal.Registry").await?;
        registry.call::<_, _, ()>("Register", &(APP_ID, Options::new())).await?;
        let proxy = zbus::Proxy::new(&bus, DESTINATION, PATH, SHORTCUTS).await?;
        let props = request(
            &proxy,
            "CreateSession",
            "capture_create",
            |options| {
                options.insert("session_handle_token", Value::from("capture"));
            },
            |options| (options,),
        )
        .await?
        .ok_or("the portal refused the session")?;
        let handle: OwnedObjectPath =
            string_property(&props, "session_handle").ok_or("the portal did not return a session")?.try_into()?;
        let session = zbus::Proxy::new_owned(bus, DESTINATION, handle, SESSION).await?;
        Ok(Self { proxy, session })
    }

    async fn listen(
        &self,
        language: Language,
        actions: &UnboundedSender<Action>,
        label: &watch::Sender<Option<String>>,
    ) -> Result<()> {
        let mut activated = self.proxy.receive_signal("Activated").await?;
        let mut changed = self.proxy.receive_signal("ShortcutsChanged").await?;
        let mut closed = self.session.receive_signal("Closed").await?;
        label.send_replace(register(self, language).await?);
        loop {
            tokio::select! {
                signal = activated.next() => {
                    let Some(signal) = signal else { break };
                    let Ok((session, id, _, options)) = signal.body().deserialize::<(OwnedObjectPath, String, u64, Properties)>() else { continue };
                    if session.as_str() == self.session.path().as_str() && id == CAPTURE {
                        let activation_token = string_property(&options, "activation_token").map(str::to_owned);
                        let _ = actions.send(Action::Capture { activation_token });
                    }
                }
                signal = changed.next() => {
                    let Some(signal) = signal else { break };
                    let Ok((session, shortcuts)) = signal.body().deserialize::<(OwnedObjectPath, Shortcuts)>() else { continue };
                    if session.as_str() == self.session.path().as_str() {
                        label.send_replace(capture_binding(shortcuts).and_then(|binding| binding.label));
                    }
                }
                _ = closed.next() => break,
            }
        }
        Ok(())
    }
}

impl Backend for Portal {
    async fn existing(&self) -> Result<Option<Binding>> {
        let response =
            request(&self.proxy, "ListShortcuts", "capture_list", |_| {}, |options| (self.session.path(), options))
                .await?
                .ok_or("the portal refused to list shortcuts")?;
        read_binding(response)
    }

    async fn bind(&self, language: Language) -> Result<Option<Binding>> {
        let description = match language {
            Language::Pt => "Abrir a captura rápida",
            Language::En => "Open quick capture",
        };
        let shortcut = HashMap::from([
            ("description", Value::from(description)),
            ("preferred_trigger", Value::from("CTRL+SHIFT+space")),
        ]);
        let response = request(
            &self.proxy,
            "BindShortcuts",
            "capture_bind",
            |_| {},
            |options| (self.session.path(), vec![(CAPTURE, shortcut)], "", options),
        )
        .await?;
        response.map_or(Ok(None), read_binding)
    }
}

pub async fn run(
    language: Language,
    actions: &UnboundedSender<Action>,
    label: &watch::Sender<Option<String>>,
    mut stopped: oneshot::Receiver<()>,
) -> Result<()> {
    let portal = tokio::select! {
        portal = tokio::time::timeout(REQUEST_TIMEOUT, Portal::open()) => portal??,
        _ = &mut stopped => return Ok(()),
    };
    let result = tokio::select! {
        result = portal.listen(language, actions, label) => result,
        _ = &mut stopped => Ok(()),
    };
    let _ = tokio::time::timeout(Duration::from_secs(1), portal.session.call::<_, _, ()>("Close", &())).await;
    result
}

// Subscribe before calling the method so that an immediate response cannot get lost.
async fn request<'a, Body>(
    proxy: &zbus::Proxy<'_>,
    method: &str,
    token: &'static str,
    setup: impl FnOnce(&mut Options<'a>),
    body: impl FnOnce(Options<'a>) -> Body,
) -> Result<Option<Properties>>
where
    Body: serde::Serialize + zbus::zvariant::DynamicType + Sync,
{
    let bus = proxy.connection();
    let sender = bus.unique_name().ok_or("the portal needs a unique bus name")?;
    let sender = sender.as_str().trim_start_matches(':').replace('.', "_");
    let expected = format!("{PATH}/request/{sender}/{token}");
    let reply = zbus::Proxy::new(bus, DESTINATION, expected.as_str(), REQUEST).await?;
    let mut signals = reply.receive_signal("Response").await?;
    let mut options = HashMap::from([("handle_token", Value::from(token))]);
    setup(&mut options);
    let handle: OwnedObjectPath = proxy.call(method, &body(options)).await?;
    if handle.as_str() != expected {
        return Err("the portal returned an unexpected request path".into());
    }
    // Bind may be waiting for a person to answer the system dialog.
    let signal = if method == "BindShortcuts" {
        signals.next().await
    } else {
        tokio::time::timeout(REQUEST_TIMEOUT, signals.next()).await?
    }
    .ok_or("the portal did not answer")?;
    let (status, results): (u32, Properties) = signal.body().deserialize()?;
    Ok((status == 0).then_some(results))
}

fn string_property<'a>(props: &'a Properties, key: &str) -> Option<&'a str> {
    <&str>::try_from(props.get(key)?).ok()
}

fn read_binding(mut response: Properties) -> Result<Option<Binding>> {
    let shortcuts = response.remove("shortcuts").ok_or("the portal did not return a list of shortcuts")?;
    Ok(capture_binding(Shortcuts::try_from(shortcuts)?))
}

fn capture_binding(shortcuts: Shortcuts) -> Option<Binding> {
    let (_, props) = shortcuts.into_iter().find(|(id, _)| id == CAPTURE)?;
    let label = string_property(&props, "trigger_description").filter(|label| !label.trim().is_empty());
    Some(Binding { label: label.map(str::to_owned) })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_capture_trigger_exactly_as_reported_by_the_portal() {
        let shortcuts = vec![
            ("another".into(), Properties::new()),
            (
                CAPTURE.into(),
                HashMap::from([(
                    "trigger_description".into(),
                    OwnedValue::from(zbus::zvariant::Str::from("⇧+Ctrl+Space")),
                )]),
            ),
        ];
        assert_eq!(capture_binding(shortcuts).and_then(|binding| binding.label).as_deref(), Some("⇧+Ctrl+Space"));
        assert_eq!(capture_binding(vec![(CAPTURE.into(), Properties::new())]), Some(Binding { label: None }));
        assert_eq!(capture_binding(vec![]), None);
    }

    #[test]
    fn rejects_a_response_without_a_list_of_shortcuts() {
        assert!(read_binding(Properties::new()).is_err());
        let wrong = HashMap::from([("shortcuts".into(), OwnedValue::from(zbus::zvariant::Str::from("capture")))]);
        assert!(read_binding(wrong).is_err());
        let empty: Shortcuts = vec![];
        let listed = HashMap::from([("shortcuts".into(), OwnedValue::try_from(Value::from(empty)).expect("value"))]);
        assert_eq!(read_binding(listed).expect("a list"), None);
    }
}
