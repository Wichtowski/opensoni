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
    bus.method_timeout(CALL_TIMEOUT)
        .build()
        .await
        .map_err(|error| format!("The D-Bus {name} bus: {error}"))
}
