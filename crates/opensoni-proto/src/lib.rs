//! Codec for the Bluetooth serial protocol spoken by Sony headphones.
//!
//! This crate does no I/O. It turns payloads into wire frames and wire bytes
//! back into frames, so everything here can be unit-tested without hardware.
//!
//! Wire format (all of it except the markers is escaped):
//!
//! ```text
//! 0x3E | data_type | seq | len (u32 BE) | payload | checksum | 0x3C
//! ```
//!
//! Protocol knowledge comes from Plutoberth/SonyHeadphonesClient and
//! mos9527/SonyHeadphonesClient (both MIT). See `docs/PROTOCOL.md`.

pub mod behaviour;
pub mod command;
pub mod events;
pub mod frame;
pub mod profile;
pub mod sound;

pub use frame::{DataType, Decoder, Frame, FrameError};

use uuid::{Uuid, uuid};

/// RFCOMM service UUID used by older models (protocol v1, e.g. WH-1000XM3).
pub const SERVICE_UUID_V1: Uuid = uuid!("96CC203E-5068-46AD-B32D-E316F5E069BA");

/// RFCOMM service UUID used by newer models (protocol v2, e.g. WH-1000XM5).
pub const SERVICE_UUID_V2: Uuid = uuid!("956C7B26-D49A-4BA8-B03F-B17D393CB6E2");

/// Which protocol generation a device speaks, decided by the service UUID it exposes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolVersion {
    V1,
    V2,
}

impl ProtocolVersion {
    pub fn service_uuid(self) -> Uuid {
        match self {
            Self::V1 => SERVICE_UUID_V1,
            Self::V2 => SERVICE_UUID_V2,
        }
    }

    /// Prefers v2 when a device exposes both.
    pub fn from_service_uuids<'a>(uuids: impl IntoIterator<Item = &'a Uuid>) -> Option<Self> {
        let mut found = None;
        for id in uuids {
            if *id == SERVICE_UUID_V2 {
                return Some(Self::V2);
            }
            if *id == SERVICE_UUID_V1 {
                found = Some(Self::V1);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_v2_when_both_are_exposed() {
        let uuids = [SERVICE_UUID_V1, SERVICE_UUID_V2];
        assert_eq!(
            ProtocolVersion::from_service_uuids(&uuids),
            Some(ProtocolVersion::V2)
        );
    }

    #[test]
    fn unknown_device_has_no_version() {
        let uuids = [Uuid::nil()];
        assert_eq!(ProtocolVersion::from_service_uuids(&uuids), None);
    }
}
