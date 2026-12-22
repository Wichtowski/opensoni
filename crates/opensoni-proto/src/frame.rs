//! Framing: markers, escaping, length prefix and checksum.

use thiserror::Error;

const START_MARKER: u8 = 0x3E; // '>'
const END_MARKER: u8 = 0x3C; // '<'
const ESCAPE: u8 = 0x3D; // '='

/// type + seq + 4-byte length + checksum
const MIN_UNESCAPED_LEN: usize = 7;

/// Frames larger than this are treated as garbage. Real frames are far smaller.
pub const MAX_FRAME_LEN: usize = 4096;

/// The first byte inside a frame: what kind of message this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataType {
    Data,
    Ack,
    /// Main command channel ("MDR"). Most settings travel here.
    DataMdr,
    /// Secondary command channel used by newer models.
    DataMdrNo2,
    /// Any value we don't name yet. Kept so unknown traffic still round-trips.
    Other(u8),
}

impl DataType {
    pub fn to_byte(self) -> u8 {
        match self {
            Self::Data => 0,
            Self::Ack => 1,
            Self::DataMdr => 12,
            Self::DataMdrNo2 => 14,
            Self::Other(b) => b,
        }
    }

    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => Self::Data,
            1 => Self::Ack,
            12 => Self::DataMdr,
            14 => Self::DataMdrNo2,
            other => Self::Other(other),
        }
    }
}

/// One decoded message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub data_type: DataType,
    /// Sequence number. Devices alternate between 0 and 1.
    pub seq: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FrameError {
    #[error("frame too short: {0} bytes after unescaping")]
    TooShort(usize),
    #[error("frame longer than {MAX_FRAME_LEN} bytes")]
    TooLong,
    #[error("escape byte at end of frame")]
    DanglingEscape,
    #[error("invalid escape sequence 0x3D 0x{0:02X}")]
    BadEscape(u8),
    #[error("length field says {declared} bytes, frame carries {actual}")]
    LengthMismatch { declared: usize, actual: usize },
    #[error("checksum 0x{expected:02X} expected, got 0x{actual:02X}")]
    BadChecksum { expected: u8, actual: u8 },
}

impl Frame {
    pub fn new(data_type: DataType, seq: u8, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            data_type,
            seq,
            payload: payload.into(),
        }
    }

    /// The acknowledgement a receiver sends back for `seq`.
    ///
    /// Sony devices answer seq 0 with an ACK carrying seq 1 and vice versa.
    pub fn ack_for(seq: u8) -> Self {
        Self::new(DataType::Ack, 1u8.wrapping_sub(seq), Vec::new())
    }

    /// Encodes the frame into wire bytes, markers included.
    pub fn encode(&self) -> Vec<u8> {
        let len = u32::try_from(self.payload.len()).expect("payload larger than u32::MAX");

        let mut raw = Vec::with_capacity(MIN_UNESCAPED_LEN + self.payload.len());
        raw.push(self.data_type.to_byte());
        raw.push(self.seq);
        raw.extend_from_slice(&len.to_be_bytes());
        raw.extend_from_slice(&self.payload);
        raw.push(checksum(&raw));

        let mut out = Vec::with_capacity(raw.len() + 8);
        out.push(START_MARKER);
        escape_into(&raw, &mut out);
        out.push(END_MARKER);
        out
    }

    /// Decodes the bytes between the markers (markers excluded).
    pub fn decode_body(escaped: &[u8]) -> Result<Self, FrameError> {
        let raw = unescape(escaped)?;
        if raw.len() < MIN_UNESCAPED_LEN {
            return Err(FrameError::TooShort(raw.len()));
        }

        let (body, checksum_byte) = raw.split_at(raw.len() - 1);
        let expected = checksum(body);
        if expected != checksum_byte[0] {
            return Err(FrameError::BadChecksum {
                expected,
                actual: checksum_byte[0],
            });
        }

        let declared = u32::from_be_bytes([body[2], body[3], body[4], body[5]]) as usize;
        let payload = &body[6..];
        if declared != payload.len() {
            return Err(FrameError::LengthMismatch {
                declared,
                actual: payload.len(),
            });
        }

        Ok(Self::new(DataType::from_byte(body[0]), body[1], payload))
    }
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, b| acc.wrapping_add(*b))
}

fn escape_into(raw: &[u8], out: &mut Vec<u8>) {
    for &b in raw {
        match b {
            END_MARKER | ESCAPE | START_MARKER => {
                out.push(ESCAPE);
                // 0x3C -> 0x2C, 0x3D -> 0x2D, 0x3E -> 0x2E
                out.push(b & !0x10);
            }
            _ => out.push(b),
        }
    }
}

fn unescape(escaped: &[u8]) -> Result<Vec<u8>, FrameError> {
    let mut out = Vec::with_capacity(escaped.len());
    let mut iter = escaped.iter();
    while let Some(&b) = iter.next() {
        if b != ESCAPE {
            out.push(b);
            continue;
        }
        match iter.next() {
            None => return Err(FrameError::DanglingEscape),
            Some(&e @ 0x2C..=0x2E) => out.push(e | 0x10),
            Some(&other) => return Err(FrameError::BadEscape(other)),
        }
    }
    Ok(out)
}

/// Streaming decoder. Feed it whatever the socket returns; pull frames out.
///
/// Bytes outside a start/end marker pair are skipped, so it recovers from
/// garbage and half-received frames on its own.
#[derive(Debug, Default)]
pub struct Decoder {
    buf: Vec<u8>,
    in_frame: bool,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds bytes and returns every frame (or framing error) completed by them.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<Frame, FrameError>> {
        let mut out = Vec::new();
        for &b in bytes {
            match (self.in_frame, b) {
                (_, START_MARKER) => {
                    // A new start marker always resets: the previous frame was cut off.
                    self.buf.clear();
                    self.in_frame = true;
                }
                (true, END_MARKER) => {
                    out.push(Frame::decode_body(&self.buf));
                    self.buf.clear();
                    self.in_frame = false;
                }
                (true, _) => {
                    if self.buf.len() >= MAX_FRAME_LEN * 2 {
                        out.push(Err(FrameError::TooLong));
                        self.buf.clear();
                        self.in_frame = false;
                    } else {
                        self.buf.push(b);
                    }
                }
                (false, _) => {} // noise between frames
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_plain_frame() {
        let frame = Frame::new(DataType::DataMdr, 0, vec![0x68, 0x02, 0x01]);
        let wire = frame.encode();
        assert_eq!(wire.first(), Some(&START_MARKER));
        assert_eq!(wire.last(), Some(&END_MARKER));
        assert_eq!(Frame::decode_body(&wire[1..wire.len() - 1]), Ok(frame));
    }

    #[test]
    fn escapes_marker_bytes_in_the_payload() {
        let frame = Frame::new(DataType::DataMdr, 1, vec![0x3C, 0x3D, 0x3E]);
        let wire = frame.encode();
        let inner = &wire[1..wire.len() - 1];
        assert!(!inner.contains(&START_MARKER));
        assert!(!inner.contains(&END_MARKER));
        assert_eq!(Frame::decode_body(inner), Ok(frame));
    }

    #[test]
    fn known_bytes_for_an_ack() {
        // type 1, seq 1, len 0, checksum 1+1 = 2
        assert_eq!(
            Frame::ack_for(0).encode(),
            vec![0x3E, 0x01, 0x01, 0, 0, 0, 0, 0x02, 0x3C]
        );
    }

    #[test]
    fn ack_flips_the_sequence_number() {
        assert_eq!(Frame::ack_for(0).seq, 1);
        assert_eq!(Frame::ack_for(1).seq, 0);
    }

    #[test]
    fn rejects_a_bad_checksum() {
        let mut wire = Frame::new(DataType::DataMdr, 0, vec![1, 2, 3]).encode();
        let checksum_pos = wire.len() - 2;
        wire[checksum_pos] ^= 0xFF;
        assert!(matches!(
            Frame::decode_body(&wire[1..wire.len() - 1]),
            Err(FrameError::BadChecksum { .. })
        ));
    }

    #[test]
    fn rejects_an_invalid_escape() {
        assert_eq!(
            Frame::decode_body(&[0x3D, 0x99]),
            Err(FrameError::BadEscape(0x99))
        );
        assert_eq!(
            Frame::decode_body(&[0x00, 0x3D]),
            Err(FrameError::DanglingEscape)
        );
    }

    #[test]
    fn decoder_handles_split_reads_and_noise() {
        let a = Frame::new(DataType::DataMdr, 0, vec![0x3E, 7]);
        let b = Frame::ack_for(0);
        let mut stream = vec![0xFF, 0x00]; // noise before
        stream.extend(a.encode());
        stream.extend([0x11]); // noise between
        stream.extend(b.encode());

        let mut decoder = Decoder::new();
        let mut frames = Vec::new();
        for chunk in stream.chunks(3) {
            frames.extend(decoder.push(chunk).into_iter().map(Result::unwrap));
        }
        assert_eq!(frames, vec![a, b]);
    }

    #[test]
    fn decoder_recovers_after_a_cut_off_frame() {
        let good = Frame::ack_for(1);
        let mut stream = vec![START_MARKER, 0x0C, 0x00]; // cut off, no end marker
        stream.extend(good.encode());

        let frames = Decoder::new().push(&stream);
        assert_eq!(frames, vec![Ok(good)]);
    }
}
