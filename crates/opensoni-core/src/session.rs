//! Request/ACK handling on top of a byte transport.
//!
//! Sony devices expect stop-and-wait: send one frame with seq `s`, wait for an
//! ACK carrying `1 - s`, then flip `s`. Frames the device sends us get an ACK
//! back the same way.

use std::sync::Arc;
use std::time::Duration;

use opensoni_proto::profile::Request;
use opensoni_proto::{DataType, Decoder, Frame};
use opensoni_transport::Transport;
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{Mutex, broadcast, mpsc};
use tokio::task::JoinHandle;

use crate::CoreError;

#[derive(Clone, Copy, Debug)]
pub struct SessionConfig {
    pub ack_timeout: Duration,
    pub attempts: u32,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            ack_timeout: Duration::from_millis(800),
            attempts: 3,
        }
    }
}

struct SendState {
    seq: u8,
    acks: mpsc::UnboundedReceiver<u8>,
    usable: bool,
}

pub struct Session<T: Transport> {
    writer: Arc<Mutex<WriteHalf<T>>>,
    send_state: Mutex<SendState>,
    frames: broadcast::Sender<Frame>,
    config: SessionConfig,
    reader: JoinHandle<()>,
}

impl<T: Transport> Session<T> {
    /// Splits the transport and starts the reader task on the current Tokio runtime.
    pub fn new(transport: T, config: SessionConfig) -> Self {
        Self::with_listener(transport, config, |_| {})
    }

    pub(crate) fn with_listener(
        transport: T,
        config: SessionConfig,
        listener: impl Fn(Option<&Frame>) + Send + Sync + 'static,
    ) -> Self {
        let (read_half, write_half) = tokio::io::split(transport);
        let writer = Arc::new(Mutex::new(write_half));
        let (ack_tx, ack_rx) = mpsc::unbounded_channel();
        let (frames, _) = broadcast::channel(64);

        let reader = tokio::spawn({
            let writer = writer.clone();
            let frames = frames.clone();
            async move {
                read_loop(read_half, writer, ack_tx, frames, &listener).await;
                listener(None);
            }
        });

        Self {
            writer,
            send_state: Mutex::new(SendState {
                seq: 0,
                acks: ack_rx,
                usable: true,
            }),
            frames,
            config,
            reader,
        }
    }

    pub fn frames(&self) -> broadcast::Receiver<Frame> {
        self.frames.subscribe()
    }

    pub(crate) async fn request<R>(
        &self,
        request: Request,
        timeout: Duration,
        decode: impl Fn(&Frame) -> Option<R>,
    ) -> Result<Option<R>, CoreError> {
        let mut frames = self.frames();
        let matcher = request.clone();
        self.send(request.table, request.payload).await?;
        Ok(wait_for_frame(&mut frames, timeout, |frame| {
            matcher.matches(frame).then(|| decode(frame)).flatten()
        })
        .await)
    }

    /// Sends one frame and waits for its ACK, retrying on timeout.
    pub async fn send(&self, data_type: DataType, payload: Vec<u8>) -> Result<(), CoreError> {
        let mut state = self.send_state.lock().await;
        if !state.usable {
            return Err(CoreError::Disconnected);
        }
        let frame = Frame::new(data_type, state.seq, payload);
        let expected_ack = Frame::ack_for(state.seq).seq;
        let bytes = frame.encode();

        // Drop ACKs left over from earlier timeouts.
        while state.acks.try_recv().is_ok() {}

        for attempt in 1..=self.config.attempts {
            if let Err(error) = self.writer.lock().await.write_all(&bytes).await {
                state.usable = false;
                return Err(error.into());
            }
            tracing::trace!(?data_type, seq = frame.seq, attempt, "sent frame");

            let deadline = tokio::time::Instant::now() + self.config.ack_timeout;
            loop {
                match tokio::time::timeout_at(deadline, state.acks.recv()).await {
                    Ok(Some(seq)) if seq == expected_ack => {
                        state.seq = 1u8.wrapping_sub(state.seq);
                        return Ok(());
                    }
                    Ok(Some(stale)) => tracing::debug!(stale, expected_ack, "ignoring stale ACK"),
                    Ok(None) => return Err(CoreError::Disconnected),
                    Err(_) => break, // timed out: retry
                }
            }
        }

        state.usable = false;
        Err(CoreError::NoAck {
            attempts: self.config.attempts,
        })
    }
}

impl<T: Transport> Drop for Session<T> {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

async fn read_loop<T: Transport>(
    mut reader: ReadHalf<T>,
    writer: Arc<Mutex<WriteHalf<T>>>,
    acks: mpsc::UnboundedSender<u8>,
    frames: broadcast::Sender<Frame>,
    listener: &(impl Fn(Option<&Frame>) + Sync),
) {
    let mut decoder = Decoder::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(error = %e, "transport read failed");
                break;
            }
        };
        for result in decoder.push(&buf[..n]) {
            let frame = match result {
                Ok(frame) => frame,
                Err(e) => {
                    tracing::warn!(error = %e, "dropping malformed frame");
                    continue;
                }
            };
            if frame.data_type == DataType::Ack {
                let _ = acks.send(frame.seq);
                continue;
            }
            let ack = Frame::ack_for(frame.seq).encode();
            if let Err(e) = writer.lock().await.write_all(&ack).await {
                tracing::warn!(error = %e, "failed to ACK device frame");
                return;
            }
            // No subscribers is fine.
            listener(Some(&frame));
            let _ = frames.send(frame);
        }
    }
    tracing::info!("device closed the connection");
}

pub(crate) async fn wait_for_frame<R>(
    frames: &mut broadcast::Receiver<Frame>,
    timeout: Duration,
    decode: impl Fn(&Frame) -> Option<R>,
) -> Option<R> {
    tokio::time::timeout(timeout, async {
        loop {
            match frames.recv().await {
                Ok(frame) => {
                    if let Some(report) = decode(&frame) {
                        return Some(report);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensoni_transport::fake::{self, FakeOptions};

    #[tokio::test]
    async fn alternates_sequence_numbers() {
        let (host, fake) = fake::spawn(FakeOptions::default());
        let session = Session::new(host, SessionConfig::default());

        for _ in 0..3 {
            session.send(DataType::DataMdr, vec![1]).await.unwrap();
        }

        let seqs: Vec<u8> = fake.received().iter().map(|f| f.seq).collect();
        assert_eq!(seqs, vec![0, 1, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_after_the_configured_attempts() {
        let (host, fake) = fake::spawn(FakeOptions { ack: false });
        let config = SessionConfig {
            ack_timeout: Duration::from_millis(100),
            attempts: 2,
        };
        let session = Session::new(host, config);

        let err = session.send(DataType::DataMdr, vec![1]).await.unwrap_err();

        assert!(matches!(err, CoreError::NoAck { attempts: 2 }));
        assert_eq!(fake.received().len(), 2);
    }

    #[tokio::test]
    async fn acks_frames_from_the_device_and_publishes_them() {
        let (mut device_end, host_end) = tokio::io::duplex(1024);
        let session = Session::new(host_end, SessionConfig::default());
        let mut frames = session.frames();

        let notify = Frame::new(DataType::DataMdr, 0, vec![0x69, 0x02]);
        device_end.write_all(&notify.encode()).await.unwrap();

        assert_eq!(frames.recv().await.unwrap(), notify);
        let mut buf = [0u8; 16];
        let n = device_end.read(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], Frame::ack_for(0).encode().as_slice());
    }
}
