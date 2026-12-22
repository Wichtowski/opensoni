//! A fake pair of headphones in memory.
//!
//! [`spawn`] ACKs every data frame and records what it received, which is
//! enough for the session logic and the CLI demo. [`spawn_emulator`] also
//! answers GETs from a byte fixture, applies v2 noise, sound and behaviour writes and can inject
//! notifications or a disconnect.

use std::sync::{Arc, Mutex};

use opensoni_proto::{DataType, Decoder, Frame};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

/// What the fake device has received so far.
#[derive(Clone, Default, Debug)]
pub struct FakeHandle {
    received: Arc<Mutex<Vec<Frame>>>,
}

impl FakeHandle {
    pub fn received(&self) -> Vec<Frame> {
        self.received
            .lock()
            .expect("fake device mutex poisoned")
            .clone()
    }
}

/// Behaviour knobs for tests.
#[derive(Clone, Copy, Debug)]
pub struct FakeOptions {
    /// When false, the device never ACKs (to test timeouts and retries).
    pub ack: bool,
}

impl Default for FakeOptions {
    fn default() -> Self {
        Self { ack: true }
    }
}

/// Starts a fake device on the current Tokio runtime and returns the host end.
pub fn spawn(options: FakeOptions) -> (DuplexStream, FakeHandle) {
    let (host, mut device) = tokio::io::duplex(4096);
    let handle = FakeHandle::default();
    let received = handle.received.clone();

    tokio::spawn(async move {
        let mut decoder = Decoder::new();
        let mut buf = [0u8; 512];
        loop {
            let n = match device.read(&mut buf).await {
                Ok(0) | Err(_) => break, // host hung up
                Ok(n) => n,
            };
            for frame in decoder.push(&buf[..n]).into_iter().flatten() {
                let is_data = frame.data_type != DataType::Ack;
                let seq = frame.seq;
                received
                    .lock()
                    .expect("fake device mutex poisoned")
                    .push(frame);
                if is_data
                    && options.ack
                    && device
                        .write_all(&Frame::ack_for(seq).encode())
                        .await
                        .is_err()
                {
                    return;
                }
            }
        }
    });

    (host, handle)
}

/// Captured discovery/settings for the XM5, with a synthetic empty pairing history.
pub const XM5_FIXTURE: &str = include_str!("../fixtures/wh-1000xm5-2.5.1.txt");

#[derive(Debug, thiserror::Error)]
#[error("invalid emulator fixture on line {0}")]
pub struct FixtureError(usize);

type Replies = std::collections::HashMap<(DataType, Vec<u8>), Vec<u8>>;

fn parse_fixtures(source: &str) -> Result<Replies, FixtureError> {
    fn hex(input: &str) -> Option<Vec<u8>> {
        let (pairs, rest) = input.as_bytes().as_chunks::<2>();
        if !rest.is_empty() || pairs.is_empty() {
            return None;
        }
        pairs
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
            .collect()
    }
    let mut replies = Replies::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default();
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        let [table, request, response] = fields.as_slice() else {
            return Err(FixtureError(index + 1));
        };
        let invalid = || FixtureError(index + 1);
        let table = match *table {
            "0c" => DataType::DataMdr,
            "0e" => DataType::DataMdrNo2,
            _ => return Err(invalid()),
        };
        let old = replies.insert(
            (table, hex(request).ok_or_else(invalid)?),
            hex(response).ok_or_else(invalid)?,
        );
        if old.is_some() {
            return Err(invalid());
        }
    }
    Ok(replies)
}

enum EmulatorAction {
    Notify(DataType, Vec<u8>),
    Disconnect,
}

pub struct EmulatorHandle {
    observed: FakeHandle,
    actions: tokio::sync::mpsc::UnboundedSender<EmulatorAction>,
}

impl EmulatorHandle {
    pub fn received(&self) -> Vec<Frame> {
        self.observed.received()
    }

    pub fn notify(&self, table: DataType, payload: impl Into<Vec<u8>>) {
        let _ = self
            .actions
            .send(EmulatorAction::Notify(table, payload.into()));
    }

    pub fn disconnect(&self) {
        let _ = self.actions.send(EmulatorAction::Disconnect);
    }
}

/// Starts a stateful v2 emulator. GET replies precede ACKs to exercise both streams.
pub fn spawn_emulator(source: &str) -> Result<(DuplexStream, EmulatorHandle), FixtureError> {
    let mut replies = parse_fixtures(source)?;
    let (host, mut device) = tokio::io::duplex(4096);
    let observed = FakeHandle::default();
    let received = observed.received.clone();
    let (actions, mut inbox) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut decoder = Decoder::new();
        let mut bytes = [0; 512];
        let mut next_seq = 0;
        loop {
            let count = tokio::select! {
                read = device.read(&mut bytes) => match read {
                    Ok(n) if n > 0 => n,
                    _ => return,
                },
                action = inbox.recv() => {
                    let Some(EmulatorAction::Notify(table, payload)) = action else { return; };
                    if table == DataType::DataMdr {
                        if let [0x69, 0x17, rest @ ..] = payload.as_slice() {
                            replies.insert((table, vec![0x66,0x17]), [vec![0x67,0x17],rest.to_vec()].concat());
                        } else if let [0x25, id, fields @ ..] = payload.as_slice() {
                            replies.insert((table, vec![0x22,*id]), [vec![0x23,*id],fields.to_vec()].concat());
                        }
                    }
                    if device.write_all(&Frame::new(table,next_seq,payload).encode()).await.is_err() { return; }
                    next_seq ^= 1;
                    continue;
                }
            };
            for frame in decoder.push(&bytes[..count]).into_iter().flatten() {
                if frame.data_type == DataType::Ack {
                    continue;
                }
                received
                    .lock()
                    .expect("fake device mutex poisoned")
                    .push(frame.clone());
                let response = replies.get(&(frame.data_type, frame.payload.clone()));
                if let Some(payload) = response {
                    if device
                        .write_all(&Frame::new(frame.data_type, next_seq, payload.clone()).encode())
                        .await
                        .is_err()
                    {
                        return;
                    }
                    next_seq ^= 1;
                }
                if device
                    .write_all(&Frame::ack_for(frame.seq).encode())
                    .await
                    .is_err()
                {
                    return;
                }
                if frame.data_type == DataType::DataMdr
                    && let [
                        0x68,
                        0x17,
                        0x01,
                        enabled @ (0 | 1),
                        mode @ (0 | 1),
                        voice @ (0 | 1),
                        level @ (0..=20),
                    ] = *frame.payload.as_slice()
                    && replies.contains_key(&(frame.data_type, vec![0x66, 0x17]))
                {
                    let state = vec![0x67, 0x17, 1, enabled, mode, voice, level];
                    let mut notification = state.clone();
                    notification[0] = 0x69;
                    replies.insert((frame.data_type, vec![0x66, 0x17]), state);
                    if device
                        .write_all(&Frame::new(frame.data_type, next_seq, notification).encode())
                        .await
                        .is_err()
                    {
                        return;
                    }
                    next_seq ^= 1;
                }
                if let Some(notification) =
                    apply_write(&mut replies, frame.data_type, &frame.payload)
                {
                    if device
                        .write_all(&Frame::new(frame.data_type, next_seq, notification).encode())
                        .await
                        .is_err()
                    {
                        return;
                    }
                    next_seq ^= 1;
                }
            }
        }
    });
    Ok((host, EmulatorHandle { observed, actions }))
}

/// Applies a v2 SET to the stored GET reply (`opcode − 2`, same inquiry) and
/// returns the notification (`opcode + 1`) when the command family has one.
///
/// Covers EQ (`58`), audio (`E8`), system (`F8`, `FC`), power (`28`), the
/// NC/AMB button (`68 30`) and general settings (`D8`) on T1, and source switch
/// (`38`) and voice guidance (`48`) on T2. A write must have the same shape as
/// the stored value; a preset-only EQ write keeps the stored steps, since the
/// emulator doesn't know each preset's curve. Voice guidance only replaces the
/// on/off byte (the reply also carries the language) and has no notification.
fn apply_write(replies: &mut Replies, table: DataType, payload: &[u8]) -> Option<Vec<u8>> {
    let (&opcode, rest) = payload.split_first()?;
    let (&inquiry, body) = rest.split_first()?;
    let supported = match table {
        DataType::DataMdr => {
            matches!(opcode, 0x28 | 0x58 | 0x68 | 0xD8 | 0xE8 | 0xF8 | 0xFC)
                && !(opcode == 0x68 && inquiry == 0x17)
        }
        DataType::DataMdrNo2 => matches!(opcode, 0x38 | 0x48),
        _ => false,
    };
    if !supported {
        return None;
    }
    let key = (table, vec![opcode - 2, inquiry]);
    let current = replies.get(&key)?.get(2..)?.to_vec();
    let body = match (opcode, body) {
        (0x58, &[preset, 0]) => {
            let mut stored = current;
            *stored.first_mut()? = preset;
            stored
        }
        (0x58, &[_, count, ref steps @ ..]) if steps.len() == count as usize => body.to_vec(),
        (0x48, &[value]) if table == DataType::DataMdrNo2 => {
            let mut stored = current;
            *stored.first_mut()? = value;
            replies.insert(key, [vec![opcode - 1, inquiry], stored].concat());
            return None;
        }
        _ if body.len() == current.len() => body.to_vec(),
        _ => return None,
    };
    replies.insert(key, [vec![opcode - 1, inquiry], body.clone()].concat());
    Some([vec![opcode + 1, inquiry], body].concat())
}
