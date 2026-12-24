//! Connections to D-Bus.

use std::time::Duration;

use zbus::Connection;
use zbus::connection::Builder;

/// So a program that hangs can't hold automation up.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);

/// The bus of the user's session, with their desktop and apps.
pub async fn session() -> Result<Connection, String> {
    connect(Builder::session(), "session").await
}

/// The bus of the whole computer, with services such as BlueZ.
pub async fn system() -> Result<Connection, String> {
    connect(Builder::system(), "system").await
}

async fn connect(bus: Builder<'_>, name: &str) -> Result<Connection, String> {
    build(bus, CALL_TIMEOUT)
        .await
        .map_err(|error| format!("The D-Bus {name} bus: {error}"))
}

/// `limit` is how long a call may take on this connection.
pub async fn build(bus: Builder<'_>, limit: Duration) -> zbus::Result<Connection> {
    bus.method_timeout(limit)
        .serve_at("/", Listening)
        .build()
        .await
}

/// Has zbus listen for calls before the connection is up. Otherwise it starts to in
/// the background once the first object is added, and calls that arrive before that
/// are never answered, such as the first window that KWin's script reports.
struct Listening;

#[zbus::interface(name = "io.github.opensoni.Listening")]
impl Listening {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::private_bus::PrivateBus;

    #[tokio::test]
    async fn a_connection_answers_from_the_start() {
        let Some(bus) = PrivateBus::start("bus") else {
            return;
        };
        let us = bus.connect().await;
        let caller = bus.connect_with_timeout(Duration::from_secs(1)).await;
        let peer = Some("org.freedesktop.DBus.Peer");
        let answer = caller
            .call_method(us.unique_name(), "/", peer, "Ping", &())
            .await;
        assert!(answer.is_ok(), "{answer:?}");
    }
}
