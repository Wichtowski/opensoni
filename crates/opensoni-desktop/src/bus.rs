//! The user's D-Bus session.

use std::time::Duration;

use zbus::Connection;
use zbus::connection::Builder;

/// So a program that hangs can't hold automation up.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);

pub async fn session() -> Result<Connection, String> {
    Builder::session()
        .method_timeout(CALL_TIMEOUT)
        .build()
        .await
        .map_err(|error| format!("The D-Bus session: {error}"))
}
