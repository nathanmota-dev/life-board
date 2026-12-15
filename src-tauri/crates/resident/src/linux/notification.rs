//! Desktop notifications through `org.freedesktop.Notifications`.

use std::collections::HashMap;

use life_board_api::services::pomodoro::timer::Phase;
use zbus::Connection;
use zbus::zvariant::Value;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Says that a phase ended. A missing notification service is only logged.
pub async fn phase_done(connection: impl Future<Output = zbus::Result<Connection>>, finished: Phase) {
    let title = if finished == Phase::Focus { "Focus session complete" } else { "Break's over" };
    let sent = async {
        let hints: HashMap<&str, Value<'_>> = HashMap::new();
        let body = ("Life Board (MVP)", 0u32, "life-board-app", title, "", Vec::<&str>::new(), hints, -1i32);
        connection.await?.call_method(Some(NAME), PATH, Some(NAME), "Notify", &body).await
    };
    if let Err(error) = sent.await {
        tracing::warn!("notification failed: {error}");
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use tokio::net::UnixStream;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
    use zbus::connection::Builder;

    use super::*;

    struct Service(UnboundedSender<String>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Service {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: &str,
            _replaces: u32,
            _icon: &str,
            summary: String,
            _body: &str,
            _actions: Vec<String>,
            _hints: HashMap<String, Value<'_>>,
            _timeout: i32,
        ) -> u32 {
            let _ = self.0.send(summary);
            1
        }
    }

    #[tokio::test]
    async fn names_the_phase_that_ended() {
        let (client, server) = UnixStream::pair().expect("socket pair");
        let (sender, mut titles) = unbounded_channel();
        let service = Builder::unix_stream(server)
            .server(zbus::Guid::generate())
            .expect("server")
            .p2p()
            .serve_at(PATH, Service(sender))
            .expect("service");
        let (service, client) = tokio::join!(service.build(), Builder::unix_stream(client).p2p().build());
        let (_service, client) = (service.expect("service"), client.expect("client"));

        phase_done(std::future::ready(Ok(client.clone())), Phase::Focus).await;
        phase_done(std::future::ready(Ok(client)), Phase::ShortBreak).await;
        assert_eq!(titles.recv().await.as_deref(), Some("Focus session complete"));
        assert_eq!(titles.recv().await.as_deref(), Some("Break's over"));
    }

    #[tokio::test]
    async fn goes_on_without_a_notification_service() {
        phase_done(std::future::ready(Err(zbus::Error::InvalidReply)), Phase::Focus).await;
    }
}
