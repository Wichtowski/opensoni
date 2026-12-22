//! Byte transports to the headphones.
//!
//! Everything above this crate sees a plain async byte stream. Each OS gets
//! its own backend; tests and demos use [`fake`].
//!
//! | OS      | Backend                         | Status      |
//! |---------|---------------------------------|-------------|
//! | Linux   | BlueZ via `bluer` (feature `bluez`) | working draft |
//! | Windows | WinRT RFCOMM APIs (`windows` crate) | TODO      |
//! | macOS   | IOBluetooth via `objc2`          | TODO        |

pub mod fake;

#[cfg(all(target_os = "linux", feature = "bluez"))]
pub mod linux;

use opensoni_proto::ProtocolVersion;
use tokio::io::{AsyncRead, AsyncWrite};

/// Anything that moves bytes to and from a device.
pub trait Transport: AsyncRead + AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> Transport for T {}

/// A paired Sony device that exposes one of the known service UUIDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Bluetooth address, `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    pub name: String,
    pub version: ProtocolVersion,
    pub connected: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("Bluetooth support for this OS isn't implemented yet")]
    Unsupported,
    #[error("no paired device with address {0}")]
    DeviceNotFound(String),
    #[error("device didn't open the RFCOMM channel in time")]
    Timeout,
    #[error("Bluetooth error: {0}")]
    Backend(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Lists paired devices that look like Sony headphones.
pub async fn list_devices() -> Result<Vec<DeviceInfo>, TransportError> {
    #[cfg(all(target_os = "linux", feature = "bluez"))]
    {
        linux::list_devices().await
    }
    #[cfg(not(all(target_os = "linux", feature = "bluez")))]
    {
        Err(TransportError::Unsupported)
    }
}
