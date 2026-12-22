//! MDR v1 discovery layouts from ProtocolV1T1.hpp.

use super::{ProtocolInfo, Request, SupportFunction};
use crate::DataType;

pub(super) fn protocol(body: &[u8]) -> Option<ProtocolInfo> {
    let revision = u16::from_be_bytes(body.try_into().ok()?);
    Some(ProtocolInfo {
        revision: revision.into(),
        table1: true,
        table2: false,
    })
}

pub(super) fn support(body: &[u8]) -> Option<Vec<SupportFunction>> {
    let (&count, entries) = body.split_first()?;
    (entries.len() == count as usize).then(|| {
        entries
            .iter()
            .map(|&id| SupportFunction { id, priority: None })
            .collect()
    })
}

pub(super) fn battery_request(id: u8) -> Option<Request> {
    (id <= 2).then(|| Request::new(DataType::DataMdr, [0x10, id], 0x11, Some(0x13)))
}
