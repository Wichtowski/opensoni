//! `opensoni frames`: what the headphones send, one line per frame, for finding
//! out how they work.

use anyhow::{Result, bail};
use opensoni_core::{Device, DeviceState};
use opensoni_proto::events::{self, Log, LogEntry};
use opensoni_proto::{DataType, Frame};
use opensoni_transport::Transport;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::watch;

/// Everything the headphones send, starting with their answers to the handshake.
pub struct Recording {
    frames: broadcast::Receiver<Frame>,
    /// `frames` stays open for as long as the device exists, connected or not.
    state: watch::Receiver<DeviceState>,
}

impl Recording {
    /// Connects, and with `logs` also has the headphones send every log they
    /// keep, which they don't do by themselves.
    pub async fn start<T: Transport>(device: &Device<T>, logs: bool) -> Result<Self> {
        let recording = Self {
            frames: device.frames(),
            state: device.state(),
        };
        let state = device.initialize().await?;
        if logs {
            let kept: Vec<Log> = [Log::Action, Log::Operation]
                .into_iter()
                .filter(|log| state.keeps(*log))
                .collect();
            if kept.is_empty() {
                bail!("these headphones don't keep a log");
            }
            for log in kept {
                device.watch_log(log, true).await?;
            }
        }
        Ok(recording)
    }

    /// Waits for the next line. Fails once the headphones have disconnected.
    pub async fn next(&mut self) -> Result<String> {
        tokio::select! {
            // What came in before the end still counts.
            biased;
            frame = self.frames.recv() => match frame {
                Ok(frame) => Ok(line(&frame)),
                Err(RecvError::Lagged(skipped)) => Ok(format!("# {skipped} frames are missing here")),
                Err(RecvError::Closed) => bail!("headphones disconnected"),
            },
            _ = self.state.wait_for(|state| !state.connected) => bail!("headphones disconnected"),
        }
    }
}

/// The table and the bytes, then what they mean if that is known.
fn line(frame: &Frame) -> String {
    let table = match frame.data_type {
        DataType::DataMdr => "T1".to_owned(),
        DataType::DataMdrNo2 => "T2".to_owned(),
        other => format!("{other:?}"),
    };
    let bytes: Vec<String> = frame.payload.iter().map(|b| format!("{b:02x}")).collect();
    let bytes = bytes.join(" ");
    match meaning(frame) {
        Some(meaning) => format!("{table} {bytes}  # {meaning}"),
        None => format!("{table} {bytes}"),
    }
}

fn meaning(frame: &Frame) -> Option<String> {
    // `PERI_RET_PARAM` and `PERI_NTFY_PARAM` with either list of paired devices, not empty.
    if let (DataType::DataMdrNo2, [0x37 | 0x39, 0x00 | 0x02, 1..=0xFF, ..]) =
        (frame.data_type, frame.payload.as_slice())
    {
        return Some("names your paired devices, leave this line out when sharing".into());
    }
    if let Some(active) = events::speak_to_chat_active(frame) {
        let what = if active { "started" } else { "ended" };
        return Some(format!("Speak-to-Chat {what}"));
    }
    if let Some(message) = events::action_log(frame) {
        return Some(format!("action log: {}", printable(&message)));
    }
    let LogEntry {
        key,
        value,
        details,
    } = LogEntry::from_frame(frame)?;
    let pairs: Vec<String> = std::iter::once((key, value))
        .chain(details)
        .map(|(key, value)| match value.as_str() {
            "" => printable(&key),
            value => format!("{} = {}", printable(&key), printable(value)),
        })
        .collect();
    Some(format!("operation log: {}", pairs.join(", ")))
}

/// Text from the headphones, without anything a terminal would act on.
fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' | '\'' | '\\' => out.push(c),
            c => out.extend(c.escape_debug()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use opensoni_proto::{DataType, ProtocolVersion};
    use opensoni_transport::fake::{self, EmulatorHandle, XM5_FIXTURE};
    use tokio::io::DuplexStream;

    use super::*;

    const REMOVED: &[u8] = b"\xC9\x01\x0AunitRemove\x00\x00";

    fn t1(payload: &[u8]) -> Frame {
        Frame::new(DataType::DataMdr, 0, payload)
    }

    fn emulate(fixture: &str) -> (Device<DuplexStream>, EmulatorHandle) {
        let (host, fake) = fake::spawn_emulator(fixture).unwrap();
        (Device::new(host, ProtocolVersion::V2), fake)
    }

    /// Which logs the headphones were told to send, or not to.
    fn log_switches(fake: &EmulatorHandle) -> Vec<Vec<u8>> {
        let sent = fake.received().into_iter().map(|frame| frame.payload);
        sent.filter(|payload| payload[0] == 0xC4).collect()
    }

    async fn next(recording: &mut Recording) -> Result<String> {
        tokio::time::timeout(Duration::from_secs(5), recording.next())
            .await
            .expect("neither a frame nor an end")
    }

    #[test]
    fn shows_the_bytes_of_every_frame() {
        assert_eq!(line(&t1(&[0x25, 0x00, 0x2A, 0x00])), "T1 25 00 2a 00");
        let table_two = Frame::new(DataType::DataMdrNo2, 0, [0x47, 0x01]);
        assert_eq!(line(&table_two), "T2 47 01");
    }

    #[test]
    fn explains_what_the_headphones_logged() {
        assert_eq!(
            line(&t1(REMOVED)),
            "T1 c9 01 0a 75 6e 69 74 52 65 6d 6f 76 65 00 00  # operation log: unitRemove"
        );
        // Synthetic, in the field order of NotifyLogParamTimeSeriesOperationLog.
        let with_details = t1(b"\xC9\x01\x03key\x05press\x01\x04side\x04left");
        assert!(
            line(&with_details).ends_with("  # operation log: key = press, side = left"),
            "{}",
            line(&with_details)
        );
        // Synthetic, in the field order of NotifyLogParamActionLog.
        assert_eq!(
            line(&t1(b"\xC9\x00\x00\x09{\"a\":\"b\"}")),
            "T1 c9 00 00 09 7b 22 61 22 3a 22 62 22 7d  # action log: {\"a\":\"b\"}"
        );
    }

    #[test]
    fn keeps_control_characters_off_the_terminal() {
        for hostile in [
            b"\xC9\x01\x05\x1B[2J\n\x00\x00".as_slice(),
            b"\xC9\x00\x00\x05\x1B[2J\n",
        ] {
            let line = line(&t1(hostile));
            assert!(line.ends_with(r" log: \u{1b}[2J\n"), "{line:?}");
        }
    }

    #[test]
    fn explains_speak_to_chat() {
        assert_eq!(
            line(&t1(&[0xF5, 0x0C, 0x00, 0x01])),
            "T1 f5 0c 00 01  # Speak-to-Chat started"
        );
        assert_eq!(
            line(&t1(&[0xF5, 0x0C, 0x00, 0x00])),
            "T1 f5 0c 00 00  # Speak-to-Chat ended"
        );
    }

    #[test]
    fn warns_about_lines_that_name_other_devices() {
        // Synthetic, in the field order of PeripheralRetParam- and
        // PeripheralNotifyParamPairingDeviceManagementWithBluetoothClassOfDevice: count,
        // then address, connection status, Class of Device and name, then who may play.
        let list = [
            b"\x01AA:BB:CC:DD:EE:FF".as_slice(),
            &[0x01, 0x00, 0x00, 0x00],
            b"\x05Phone\x00",
        ]
        .concat();
        for opcode in [0x37, 0x39] {
            let payload = [&[opcode, 0x02], list.as_slice()].concat();
            let line = line(&Frame::new(DataType::DataMdrNo2, 0, payload));
            assert!(
                line.ends_with("  # names your paired devices, leave this line out when sharing"),
                "{line}"
            );
        }
        // An empty list, and which device may play, give nothing away.
        for payload in [[0x37, 0x02, 0x00, 0x00].as_slice(), &[0x37, 0x01, 0x01]] {
            let line = line(&Frame::new(DataType::DataMdrNo2, 0, payload));
            assert!(!line.contains('#'), "{line}");
        }
    }

    #[tokio::test]
    async fn records_the_logs_until_the_headphones_disconnect() {
        let (device, fake) = emulate(XM5_FIXTURE);
        let mut recording = Recording::start(&device, true).await.unwrap();
        assert_eq!(
            log_switches(&fake),
            [[0xC4, 0x00, 0x00], [0xC4, 0x01, 0x00]],
            "both logs have to be on before anyone presses a button"
        );
        // The handshake's answers come first, and protocol info opens every handshake.
        let first = next(&mut recording).await.unwrap();
        assert_eq!(first, "T1 01 00 03 00 20 16 00 00");
        fake.notify(DataType::DataMdr, REMOVED);
        while next(&mut recording).await.unwrap() != line(&t1(REMOVED)) {}
        fake.disconnect();
        let error = next(&mut recording).await.unwrap_err();
        assert_eq!(error.to_string(), "headphones disconnected");
    }

    #[tokio::test]
    async fn leaves_the_logs_alone_unless_asked() {
        let (device, fake) = emulate(XM5_FIXTURE);
        Recording::start(&device, false).await.unwrap();
        assert!(!fake.received().is_empty());
        assert_eq!(log_switches(&fake), Vec::<Vec<u8>>::new());
    }

    #[tokio::test]
    async fn turns_on_only_the_logs_the_headphones_keep() {
        // Protocol info, a made-up model and firmware, then T1 functions and no table 2.
        let rest = "0c 0000 0100030020160001\n0c 0401 05010141\n0c 0402 05020131\n0c 0600";
        let (device, fake) = emulate(&format!("{rest} 070001c2ff"));
        Recording::start(&device, true).await.unwrap();
        assert_eq!(log_switches(&fake), [[0xC4, 0x01, 0x00]]);

        let (device, fake) = emulate(&format!("{rest} 070000"));
        let error = Recording::start(&device, true).await.err().unwrap();
        assert_eq!(error.to_string(), "these headphones don't keep a log");
        assert_eq!(log_switches(&fake), Vec::<Vec<u8>>::new());
    }
}
