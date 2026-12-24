//! Pauses media when the headphones come off, and resumes it when they're back on.

use std::time::Duration;

use opensoni_ipc::Status;
use tokio::sync::watch;

use crate::config::Config;
use crate::headphones::{Ask, Forget, Headphones, connected};
use crate::pipewire::Sound;

/// How long the headphones may take to repeat what happened before they
/// connected, which is no reason to do anything.
const OLD_NEWS: Duration = Duration::from_secs(3);
/// How long to wait before acting. Headphones with a pause function of their own
/// press the pause key when they come off, and some desktops start whatever is
/// paused on that key. By now that has happened, so nothing gets paused twice.
const SETTLE: Duration = Duration::from_millis(700);

/// What this needs of the computer's media players.
pub trait Media {
    /// Pauses every player that plays, and returns their names.
    async fn pause(&self) -> Result<Vec<String>, String>;
    /// Starts these players again if they are still paused and nothing else plays.
    async fn resume(&self, players: &[String]) -> Result<(), String>;
}

/// Follows every pair of headphones that connects. `problem` gets the reason when
/// that doesn't work. Never returns.
pub async fn run(
    headphones: &Headphones,
    config: watch::Receiver<Config>,
    sound: watch::Receiver<Option<Sound>>,
    media: impl Media,
    problem: impl Fn(Option<String>),
) {
    let work = async |address: &str| {
        let _forget = Forget(&problem);
        follow(headphones, address, &sound, &media, &problem).await;
    };
    headphones
        .while_connected(config, |config| config.pause_when_taken_off, work)
        .await;
}

async fn follow(
    headphones: &Headphones,
    address: &str,
    sound: &watch::Receiver<Option<Sound>>,
    media: &impl Media,
    problem: impl Fn(Option<String>),
) {
    let mut worn = match watch(headphones, address).await {
        Ok(worn) => worn,
        Err(error) => {
            problem(Some(error));
            return std::future::pending().await;
        }
    };
    let mut status = headphones.status.clone();
    let mut paused = Vec::new();
    while status
        .wait_for(|status| is_worn(status) != worn)
        .await
        .is_ok()
    {
        // Asked right away, since the headphones may stop the sound themselves.
        // When nobody knows, it's most likely theirs.
        let playing = sound.borrow().as_ref().is_none_or(|s| s.plays_to(address));
        tokio::time::sleep(SETTLE).await;
        let now = is_worn(&status.borrow_and_update());
        let result = match now {
            _ if now == worn => Ok(()),
            Some(false) if playing => media.pause().await.map(|players| paused = players),
            Some(true) if !paused.is_empty() => media.resume(&std::mem::take(&mut paused)).await,
            _ => Ok(()),
        };
        worn = now;
        problem(result.err());
    }
}

/// Has the headphones report coming off and going back on. Returns what they say by
/// now, which may be old. Whatever differs from it later is news.
pub async fn watch(headphones: &Headphones, address: &str) -> Result<Option<bool>, String> {
    headphones.ask(address, Ask::WatchLog).await?;
    tokio::time::sleep(OLD_NEWS).await;
    Ok(is_worn(&headphones.status.borrow()))
}

pub fn is_worn(status: &Status) -> Option<bool> {
    connected(status)?.worn
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use opensoni_proto::DataType;
    use opensoni_transport::fake::{EmulatorHandle, XM5_FIXTURE};

    use super::*;
    use crate::testing::{ADDRESS, Owner, wait};

    /// Media players that only note what happens to them.
    #[derive(Default)]
    struct Stereo {
        playing: RefCell<Vec<String>>,
        log: RefCell<Vec<String>>,
    }

    impl Media for &Stereo {
        async fn pause(&self) -> Result<Vec<String>, String> {
            let players = self.playing.take();
            self.log
                .borrow_mut()
                .push(format!("paused {}", players.join(" and ")));
            Ok(players)
        }

        async fn resume(&self, players: &[String]) -> Result<(), String> {
            self.log
                .borrow_mut()
                .push(format!("resumed {}", players.join(" and ")));
            self.playing.replace(players.to_vec());
            Ok(())
        }
    }

    struct Bench {
        owner: Owner,
        config: watch::Sender<Config>,
        sound: watch::Sender<Option<Sound>>,
        stereo: Stereo,
        problem: RefCell<Option<String>>,
    }

    impl Bench {
        /// Runs `script` next to the feature, with it turned on and a song playing.
        async fn run(script: impl AsyncFnOnce(&Self)) {
            let (config, configs) = watch::channel(Config {
                pause_when_taken_off: true,
                ..Config::default()
            });
            let (sound, sounds) = watch::channel(None);
            let bench = Self {
                owner: Owner::new(),
                config,
                sound,
                stereo: Stereo::default(),
                problem: RefCell::default(),
            };
            bench.stereo.playing.replace(vec!["spotify".into()]);
            let headphones = &bench.owner.headphones;
            let problem = |problem| drop(bench.problem.replace(problem));
            tokio::select! {
                () = run(headphones, configs, sounds, &bench.stereo, problem) => panic!("it ended"),
                () = script(&bench) => {}
            }
        }

        fn log(&self) -> Vec<String> {
            self.stereo.log.take()
        }
    }

    /// The entry in the headphones' operation log for coming off or going back on.
    fn report(fake: &EmulatorHandle, worn: bool) {
        let key: &[u8] = if worn { b"unitWear" } else { b"unitRemove" };
        let length = [key.len() as u8];
        let entry = [&[0xC9, 0x01][..], &length, key, &[0x00, 0x00]].concat();
        fake.notify(DataType::DataMdr, entry);
    }

    #[tokio::test(start_paused = true)]
    async fn taking_them_off_pauses_and_putting_them_back_on_resumes() {
        Bench::run(async |bench| {
            let fake = bench.owner.connect(XM5_FIXTURE).await;
            wait(5.0).await;
            report(&fake, false);
            wait(2.0).await;
            assert_eq!(bench.log(), ["paused spotify"]);
            report(&fake, true);
            wait(2.0).await;
            assert_eq!(bench.log(), ["resumed spotify"]);
            assert_eq!(*bench.problem.borrow(), None);

            // The user paused it, so it stays paused.
            bench.stereo.playing.take();
            report(&fake, false);
            wait(2.0).await;
            report(&fake, true);
            wait(2.0).await;
            assert_eq!(bench.log(), ["paused "]);
        })
        .await;
    }

    /// They start every connection with the last thing that happened, however long
    /// ago that was.
    #[tokio::test(start_paused = true)]
    async fn old_news_changes_nothing() {
        Bench::run(async |bench| {
            let fake = bench.owner.connect(XM5_FIXTURE).await;
            wait(0.5).await;
            report(&fake, false);
            wait(10.0).await;
            report(&fake, true);
            wait(2.0).await;
            assert_eq!(bench.log(), [""; 0]);
            report(&fake, false);
            wait(2.0).await;
            assert_eq!(bench.log(), ["paused spotify"]);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn adjusting_them_for_a_moment_changes_nothing() {
        Bench::run(async |bench| {
            let fake = bench.owner.connect(XM5_FIXTURE).await;
            wait(5.0).await;
            report(&fake, false);
            wait(0.3).await;
            report(&fake, true);
            wait(2.0).await;
            assert_eq!(bench.log(), [""; 0]);
            report(&fake, false);
            wait(2.0).await;
            assert_eq!(bench.log(), ["paused spotify"]);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn music_on_the_speakers_plays_on() {
        Bench::run(async |bench| {
            let fake = bench.owner.connect(XM5_FIXTURE).await;
            bench.sound.send_replace(Some(Sound::default()));
            wait(5.0).await;
            report(&fake, false);
            wait(2.0).await;
            report(&fake, true);
            wait(2.0).await;
            assert_eq!(bench.log(), [""; 0]);

            // Some headphones stop the sound by themselves when they come off.
            let playing = vec![ADDRESS.to_lowercase()];
            let recording = Vec::new();
            let sound = Sound { recording, playing };
            bench.sound.send_replace(Some(sound));
            report(&fake, false);
            wait(0.3).await;
            bench.sound.send_replace(Some(Sound::default()));
            wait(2.0).await;
            assert_eq!(bench.log(), ["paused spotify"]);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn new_headphones_start_nothing() {
        Bench::run(async |bench| {
            let fake = bench.owner.connect(XM5_FIXTURE).await;
            wait(5.0).await;
            report(&fake, false);
            wait(2.0).await;
            assert_eq!(bench.log(), ["paused spotify"]);
            fake.disconnect();
            let fake = bench.owner.connect(XM5_FIXTURE).await;
            wait(5.0).await;
            report(&fake, true);
            wait(2.0).await;
            assert_eq!(bench.log(), [""; 0]);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn it_asks_for_reports_only_when_turned_on() {
        let asked = |fake: &EmulatorHandle| {
            let received = fake.received();
            let payloads = received.iter().map(|frame| &frame.payload[..]);
            payloads.filter(|p| *p == [0xC4, 0x01, 0x00]).count()
        };
        Bench::run(async |bench| {
            let turn = |on| {
                bench
                    .config
                    .send_modify(|config| config.pause_when_taken_off = on);
            };
            turn(false);
            let fake = bench.owner.connect(XM5_FIXTURE).await;
            wait(5.0).await;
            assert_eq!(asked(&fake), 0);
            report(&fake, false);
            wait(5.0).await;
            assert_eq!(bench.log(), [""; 0]);
            turn(true);
            wait(5.0).await;
            assert_eq!(asked(&fake), 1);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn it_says_when_headphones_do_not_report_it() {
        // Synthetic: a device that answers, but supports nothing.
        let nothing = "0c 0000 0100030020160000\n0c 0600 070000\n0e 0600 070000";
        Bench::run(async |bench| {
            let fake = bench.owner.connect(nothing).await;
            wait(1.0).await;
            let problem = bench.problem.borrow().clone();
            assert!(problem.is_some());
            fake.disconnect();
            wait(1.0).await;
            assert_eq!(*bench.problem.borrow(), None);
        })
        .await;
    }
}
