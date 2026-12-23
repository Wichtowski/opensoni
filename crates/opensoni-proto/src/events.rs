//! Things the headphones announce on their own (Phase 4): the operation log,
//! which tells when they come off or go back on, and Speak-to-Chat starting.
//!
//! Layouts come from mos9527/SonyHeadphonesClient
//! (`libmdr/include/mdr/Generated/ProtocolV2T1.hpp`). The log keys were seen on
//! a WH-1000XM6 by that project (pull request 63). TODO(protocol): what a
//! WH-1000XM5 logs hasn't been recorded yet.

use crate::profile::string;
use crate::{DataType, Frame};

const LOG_NTFY_PARAM: u8 = 0xC9;
const TIME_SERIES_OPERATIONLOG_NOTIFIER: u8 = 0x01;
const SYSTEM_NTFY_STATUS: u8 = 0xF5;
const SMART_TALKING_MODE_TYPE2: u8 = 0x0C;

/// One entry of the headphones' operation log
/// (`NotifyLogParamTimeSeriesOperationLog`, T1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    /// What happened, in the headphones' own words, such as `unitRemove`.
    pub key: String,
    pub value: String,
    pub details: Vec<(String, String)>,
}

impl LogEntry {
    pub fn from_frame(frame: &Frame) -> Option<Self> {
        let [LOG_NTFY_PARAM, TIME_SERIES_OPERATIONLOG_NOTIFIER, body @ ..] =
            frame.payload.as_slice()
        else {
            return None;
        };
        if frame.data_type != DataType::DataMdr {
            return None;
        }
        let (key, rest) = string(body)?;
        let (value, rest) = string(rest)?;
        let (&count, mut rest) = rest.split_first()?;
        let mut details = Vec::new();
        for _ in 0..count {
            let (name, tail) = string(rest)?;
            let (detail, tail) = string(tail)?;
            details.push((name, detail));
            rest = tail;
        }
        rest.is_empty().then_some(Self {
            key,
            value,
            details,
        })
    }

    /// Whether the headphones are on, when this entry is about that.
    pub fn worn(&self) -> Option<bool> {
        match self.key.as_str() {
            "unitWear" => Some(true),
            "unitRemove" => Some(false),
            _ => None,
        }
    }
}

/// Whether Speak-to-Chat is holding playback because it heard you talk
/// (`SystemNotifyStatusSmartTalking`, T1).
pub fn speak_to_chat_active(frame: &Frame) -> Option<bool> {
    let [SYSTEM_NTFY_STATUS, SMART_TALKING_MODE_TYPE2, _, effect] = *frame.payload.as_slice()
    else {
        return None;
    };
    match (frame.data_type, effect) {
        (DataType::DataMdr, 0x00) => Some(false),
        (DataType::DataMdr, 0x01) => Some(true),
        _ => None,
    }
}

pub mod v2 {
    use super::TIME_SERIES_OPERATIONLOG_NOTIFIER;

    const LOG_SET_STATUS: u8 = 0xC4;

    /// `SetLogStatusTimeSeriesOperationLog`, T1. The headphones only ACK it.
    pub fn watch_log(enabled: bool) -> Vec<u8> {
        // `EnableDisable`: `ENABLE = 0x00`, `DISABLE = 0x01`.
        vec![
            LOG_SET_STATUS,
            TIME_SERIES_OPERATIONLOG_NOTIFIER,
            u8::from(!enabled),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t1(payload: impl Into<Vec<u8>>) -> Frame {
        Frame::new(DataType::DataMdr, 0, payload)
    }

    fn entry(key: &str) -> LogEntry {
        LogEntry {
            key: key.into(),
            value: String::new(),
            details: Vec::new(),
        }
    }

    #[test]
    fn decodes_wear_entries() {
        // WH-1000XM6 (27.02) on the wire, from the reference's pull request 63:
        // `0a 'unitRemove' 00 00` after the command and inquiry.
        let removed = t1([&[0xC9, 0x01, 0x0A][..], b"unitRemove", &[0x00, 0x00]].concat());
        let removed = LogEntry::from_frame(&removed).unwrap();
        assert_eq!(removed, entry("unitRemove"));
        assert_eq!(removed.worn(), Some(false));

        let worn = t1([&[0xC9, 0x01, 0x08][..], b"unitWear", &[0x00, 0x00]].concat());
        assert_eq!(LogEntry::from_frame(&worn).unwrap().worn(), Some(true));
    }

    #[test]
    fn keeps_unknown_entries_with_their_details() {
        // Synthetic, in the field order of NotifyLogParamTimeSeriesOperationLog and
        // OperationSubInfo: key, value, count, then a key and value per detail.
        let frame = t1([
            &[0xC9, 0x01][..],
            b"\x06button",
            b"\x05press",
            &[0x01],
            b"\x04side",
            b"\x04left",
        ]
        .concat());
        let decoded = LogEntry::from_frame(&frame).unwrap();
        assert_eq!(decoded.key, "button");
        assert_eq!(decoded.value, "press");
        assert_eq!(decoded.details, [("side".to_owned(), "left".to_owned())]);
        assert_eq!(decoded.worn(), None);
    }

    #[test]
    fn rejects_other_logs_and_malformed_entries() {
        let good = [&[0xC9, 0x01, 0x08][..], b"unitWear", &[0x00, 0x00]].concat();
        // The same bytes on table 2 mean something else.
        let table_two = Frame::new(DataType::DataMdrNo2, 0, good.clone());
        assert_eq!(LogEntry::from_frame(&table_two), None);
        // Inquiry 00 is the action log, which carries a differently framed string.
        let mut action_log = good.clone();
        action_log[1] = 0x00;
        assert_eq!(LogEntry::from_frame(&t1(action_log)), None);
        // Cut short, a detail count with no details, and bytes left over.
        assert_eq!(LogEntry::from_frame(&t1(&good[..6])), None);
        let mut missing_detail = good.clone();
        *missing_detail.last_mut().unwrap() = 0x01;
        assert_eq!(LogEntry::from_frame(&t1(missing_detail)), None);
        assert_eq!(
            LogEntry::from_frame(&t1([&good[..], &[0xFF]].concat())),
            None
        );
        assert_eq!(LogEntry::from_frame(&t1([])), None);
    }

    #[test]
    fn encodes_the_log_switch() {
        // SetLogStatusTimeSeriesOperationLog: command C4, type 01, EnableDisable (ENABLE = 00).
        assert_eq!(v2::watch_log(true), [0xC4, 0x01, 0x00]);
        assert_eq!(v2::watch_log(false), [0xC4, 0x01, 0x01]);
    }

    #[test]
    fn decodes_speak_to_chat_starting_and_ending() {
        // Synthetic, in the field order of SystemNotifyStatusSmartTalking: command F5,
        // type 0C (SMART_TALKING_MODE_TYPE2), EnableDisable, SmartTalkingModeEffectStatus.
        assert_eq!(
            speak_to_chat_active(&t1([0xF5, 0x0C, 0x00, 0x01])),
            Some(true)
        );
        assert_eq!(
            speak_to_chat_active(&t1([0xF5, 0x0C, 0x00, 0x00])),
            Some(false)
        );
        // An unknown effect, another inquiry, another table and a short frame say nothing.
        assert_eq!(speak_to_chat_active(&t1([0xF5, 0x0C, 0x00, 0xFF])), None);
        assert_eq!(speak_to_chat_active(&t1([0xF5, 0x01, 0x00, 0x01])), None);
        assert_eq!(speak_to_chat_active(&t1([0xF5, 0x0C, 0x00])), None);
        let table_two = Frame::new(DataType::DataMdrNo2, 0, [0xF5, 0x0C, 0x00, 0x01]);
        assert_eq!(speak_to_chat_active(&table_two), None);
    }
}
