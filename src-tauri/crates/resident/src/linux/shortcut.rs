//! Global capture shortcut. Registration runs independently of the shell: the portal can wait
//! for a decision while the tray, API and windows are already working.

mod portal;
mod x11;

use std::error::Error;
use std::time::Duration;

use tokio::sync::{mpsc::UnboundedSender, oneshot, watch};
use tokio::task::JoinHandle;

use super::locale::Language;
use super::tray::Action;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Binding {
    // A registered binding can be disabled by the user and have no trigger.
    label: Option<String>,
}

trait Backend {
    async fn existing(&self) -> Result<Option<Binding>>;
    async fn bind(&self, language: Language) -> Result<Option<Binding>>;
}

async fn register(backend: &impl Backend, language: Language) -> Result<Option<String>> {
    let binding = match backend.existing().await? {
        Some(binding) => Some(binding),
        None => backend.bind(language).await?,
    };
    Ok(binding.and_then(|binding| binding.label))
}

#[derive(Debug, PartialEq, Eq)]
enum Session {
    Wayland,
    X11,
    Other,
}

impl Session {
    fn from_type(session: Option<&str>) -> Self {
        match session {
            Some("x11") => Self::X11,
            Some("wayland") => Self::Wayland,
            _ => Self::Other,
        }
    }
}

pub struct Shortcut {
    label: watch::Receiver<Option<String>>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Shortcut {
    pub fn start(language: Language, actions: UnboundedSender<Action>) -> Self {
        let session = Session::from_type(std::env::var("XDG_SESSION_TYPE").ok().as_deref());
        let (publish, label) = watch::channel(None);
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            let result = match session {
                Session::Wayland => portal::run(language, &actions, &publish, stopped).await,
                Session::X11 => x11::run(language, &actions, &publish, stopped).await,
                Session::Other => Ok(()),
            };
            publish.send_replace(None);
            if result.is_err() {
                tracing::warn!("the global capture shortcut is unavailable");
            }
        });
        Self { label, stop, task }
    }

    pub fn label(&self) -> Option<String> {
        self.label.borrow().clone()
    }

    pub async fn close(self) {
        let _ = self.stop.send(());
        let mut task = self.task;
        if tokio::time::timeout(Duration::from_secs(2), &mut task).await.is_err() {
            task.abort();
            let _ = task.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    struct Fake {
        existing: Result<Option<Binding>>,
        binding: Result<Option<Binding>>,
        binds: Cell<usize>,
    }

    impl Backend for Fake {
        async fn existing(&self) -> Result<Option<Binding>> {
            self.existing.as_ref().cloned().map_err(|error| error.to_string().into())
        }

        async fn bind(&self, _language: Language) -> Result<Option<Binding>> {
            self.binds.set(self.binds.get() + 1);
            self.binding.as_ref().cloned().map_err(|error| error.to_string().into())
        }
    }

    fn binding(label: Option<&str>) -> Option<Binding> {
        Some(Binding { label: label.map(str::to_owned) })
    }

    #[tokio::test]
    async fn registers_only_when_missing_and_accepts_the_backends_label() {
        for (existing, expected, binds) in [
            (None, Some("Ctrl+Alt+c"), 1),
            (binding(Some("⇧+Ctrl+Space")), Some("⇧+Ctrl+Space"), 0),
            (binding(None), None, 0),
        ] {
            let fake = Fake { existing: Ok(existing), binding: Ok(binding(Some("Ctrl+Alt+c"))), binds: Cell::new(0) };
            assert_eq!(register(&fake, Language::En).await.ok().flatten().as_deref(), expected);
            assert_eq!(fake.binds.get(), binds);
        }
    }

    #[tokio::test]
    async fn missing_portal_refusal_and_a_taken_key_have_no_label() {
        for (existing, binding, binds) in [
            (Err("missing portal".into()), Ok(None), 0),
            (Ok(None), Ok(None), 1),
            (Ok(None), Err("taken key".into()), 1),
        ] {
            let fake = Fake { existing, binding, binds: Cell::new(0) };
            assert_eq!(register(&fake, Language::En).await.ok().flatten(), None);
            assert_eq!(fake.binds.get(), binds);
        }
    }

    #[test]
    fn selects_a_backend_only_for_the_actual_session_type() {
        assert_eq!(Session::from_type(Some("x11")), Session::X11);
        assert_eq!(Session::from_type(Some("wayland")), Session::Wayland);
        assert_eq!(Session::from_type(Some("tty")), Session::Other);
        assert_eq!(Session::from_type(None), Session::Other);
    }
}
