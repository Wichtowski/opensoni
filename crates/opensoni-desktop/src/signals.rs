//! Being told to end, by a logout, by `kill` or with Ctrl+C in a terminal.

use std::time::Duration;
use std::{io, process, thread};

use tokio::runtime::Builder;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// Longer than quitting takes when it has to give up on the headphones.
const PATIENCE: Duration = Duration::from_secs(8);

/// From now on a signal doesn't end the process: the receiver hears of it, so
/// that the app can put everything back first. A second signal does end it, and
/// so does taking too long.
///
/// SIGHUP isn't one of them, since `nohup` relies on nobody listening for it.
pub fn quit_request() -> io::Result<oneshot::Receiver<()>> {
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let signals = {
        let _runtime = runtime.enter();
        Signals::listen()?
    };
    let (tell, told) = oneshot::channel();
    // On a thread of its own, so it works however busy the others are.
    thread::Builder::new()
        .name("opensoni-signals".into())
        .spawn(move || {
            runtime.block_on(signals.wait(tell, PATIENCE));
            process::exit(1);
        })?;
    Ok(told)
}

struct Signals {
    terminate: Signal,
    interrupt: Signal,
}

impl Signals {
    fn listen() -> io::Result<Self> {
        Ok(Self {
            terminate: signal(SignalKind::terminate())?,
            interrupt: signal(SignalKind::interrupt())?,
        })
    }

    /// Passes the first signal on and returns once there's no more waiting.
    async fn wait(mut self, tell: oneshot::Sender<()>, patience: Duration) {
        self.next().await;
        // Nobody hears it when the app is quitting already.
        tell.send(()).ok();
        timeout(patience, self.next()).await.ok();
    }

    async fn next(&mut self) {
        tokio::select! {
            _ = self.terminate.recv() => {}
            _ = self.interrupt.recv() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use tokio::time::{sleep, timeout};

    use super::*;

    /// How long to look for something that shouldn't happen.
    const MOMENT: Duration = Duration::from_millis(50);
    const LIMIT: Duration = Duration::from_secs(5);

    /// Tells this process to end, which it would if nobody listened.
    fn kill(signal: &str) {
        let command = format!("kill -{signal} {}", std::process::id());
        let status = Command::new("sh").args(["-c", &command]).status();
        assert!(status.unwrap().success());
    }

    /// All in one test, since every listener in the process hears every signal.
    #[tokio::test]
    async fn the_first_signal_asks_and_the_second_insists() {
        let (tell, mut told) = oneshot::channel();
        let wait = tokio::spawn(Signals::listen().unwrap().wait(tell, LIMIT * 10));
        sleep(MOMENT).await;
        assert!(told.try_recv().is_err(), "nobody asked yet");
        kill("TERM");
        assert_eq!(timeout(LIMIT, told).await, Ok(Ok(())));
        sleep(MOMENT).await;
        assert!(!wait.is_finished(), "the program may still take its time");
        kill("INT");
        timeout(LIMIT, wait).await.unwrap().unwrap();

        // Whoever asks only once isn't left waiting forever either.
        let (tell, told) = oneshot::channel();
        let wait = tokio::spawn(Signals::listen().unwrap().wait(tell, MOMENT));
        kill("INT");
        assert_eq!(timeout(LIMIT, told).await, Ok(Ok(())));
        timeout(LIMIT, wait).await.unwrap().unwrap();
    }
}
