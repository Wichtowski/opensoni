//! How long and how loud the user listens, day by day. It stays on this computer.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

pub use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::automation::View;
use crate::config::Config;
use crate::headphones::{Ask, Headphones, connected};
use crate::pipewire::Sound;
use crate::{store, wear};

/// How often to ask how loud it is, and to save the log.
const NOTE_EVERY: Duration = Duration::from_secs(60);

/// By local date.
pub type Log = BTreeMap<Date, Day>;

pub fn today() -> Date {
    jiff::Zoned::now().date()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// How long something played to the headphones.
    pub seconds: u64,
    /// `None` when the headphones didn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness: Option<Loudness>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Loudness {
    /// How much of the time the readings cover.
    pub seconds: u64,
    /// By energy, which is what adds up for the ears.
    pub average_db: f64,
    pub peak_db: u8,
}

impl Day {
    /// `level` is what the headphones read for this time, if they did.
    fn add(&mut self, seconds: u64, level: Option<u8>) {
        self.seconds += seconds;
        let Some(level) = level else { return };
        let before = self.loudness.unwrap_or(Loudness {
            seconds: 0,
            average_db: 0.0,
            peak_db: level,
        });
        let energy = |db: f64, seconds: u64| 10_f64.powf(db / 10.0) * seconds as f64;
        let sum = energy(before.average_db, before.seconds) + energy(level.into(), seconds);
        let seconds = before.seconds + seconds;
        self.loudness = Some(Loudness {
            seconds,
            average_db: 10.0 * (sum / seconds as f64).log10(),
            peak_db: before.peak_db.max(level),
        });
    }
}

/// Writes the log.
pub struct Diary<'a> {
    pub headphones: &'a Headphones,
    pub sound: watch::Receiver<Option<Sound>>,
    /// Without a file, the log lasts as long as the app.
    pub file: Option<&'a Path>,
    pub today: &'a dyn Fn() -> Date,
    /// Where the log is shown, and kept in the meantime.
    pub view: &'a watch::Sender<View>,
}

impl Diary<'_> {
    /// Notes what the user listens to while they want that, and forgets everything
    /// whenever `clear` says so. Never returns.
    pub async fn keep(
        &self,
        config: watch::Receiver<Config>,
        mut clear: mpsc::UnboundedReceiver<()>,
    ) {
        if let Some(path) = self.file {
            let (log, problem) = store::load(path);
            self.view.send_modify(|view| {
                view.listening = log;
                view.listening_problem = problem;
            });
        }
        let forget = async {
            while clear.recv().await.is_some() {
                self.change(Log::clear);
            }
            std::future::pending().await
        };
        let follow = async |address: &str| self.follow(address).await;
        let wanted = |config: &Config| config.listening_log;
        tokio::select! {
            () = self.headphones.while_connected(config, wanted, follow) => {}
            () = forget => {}
        }
    }

    /// Counts while something plays to these headphones, unless they came off.
    async fn follow(&self, address: &str) {
        let (off, mut came_off) = watch::channel(false);
        let follow_wear = async {
            // Not all headphones notice. Without that, everything that plays counts.
            if let Ok(mut worn) = wear::watch(self.headphones, address).await {
                let mut status = self.headphones.status.clone();
                while let Ok(news) = status
                    .wait_for(|status| wear::is_worn(status) != worn)
                    .await
                {
                    worn = wear::is_worn(&news);
                    off.send_replace(worn == Some(false));
                }
            }
            std::future::pending().await
        };

        let mut sound = self.sound.clone();
        let mut until = async |listening: bool| {
            loop {
                let plays = |sound: &Sound| sound.plays_to(address);
                let plays = sound.borrow_and_update().as_ref().is_some_and(plays);
                if (plays && !*came_off.borrow_and_update()) == listening {
                    return;
                }
                tokio::select! {
                    Ok(()) = sound.changed() => {}
                    Ok(()) = came_off.changed() => {}
                    else => std::future::pending().await,
                }
            }
        };
        let count = async {
            loop {
                until(true).await;
                let mut stretch = Stretch::start(self);
                let measure = async {
                    loop {
                        tokio::time::sleep(NOTE_EVERY).await;
                        let level = self.read_level(address).await;
                        stretch.note(level);
                    }
                };
                tokio::select! {
                    () = until(false) => {}
                    never = measure => never,
                }
                drop(stretch);

                // Once more, so the status doesn't go on saying how loud it was.
                let settle = async {
                    tokio::time::sleep(NOTE_EVERY).await;
                    self.read_level(address).await;
                    std::future::pending().await
                };
                tokio::select! {
                    () = until(true) => {}
                    never = settle => never,
                }
            }
        };
        tokio::select! {
            never = count => never,
            never = follow_wear => never,
        }
    }

    /// `None` when the headphones don't say. Not all of them can.
    async fn read_level(&self, address: &str) -> Option<u8> {
        let read = self.headphones.ask(address, Ask::ReadSoundPressure).await;
        read.ok()?;
        connected(&self.headphones.status.borrow())?.sound_pressure
    }

    fn change(&self, change: impl FnOnce(&mut Log)) {
        let mut log = self.view.borrow().listening.clone();
        change(&mut log);
        let saved = self.file.map(|path| {
            store::save(path, &log)
                .map_err(|error| format!("Could not save {}: {error}", path.display()))
        });
        self.view.send_modify(|view| {
            view.listening = log;
            view.listening_problem = saved.and_then(Result::err);
        });
    }
}

/// Some time of listening. However it ends, all of it counts.
struct Stretch<'a> {
    diary: &'a Diary<'a>,
    /// What comes after this isn't noted yet.
    noted: Instant,
}

impl<'a> Stretch<'a> {
    fn start(diary: &'a Diary) -> Self {
        Self {
            diary,
            noted: Instant::now(),
        }
    }

    fn note(&mut self, level: Option<u8>) {
        let seconds = self.noted.elapsed().as_secs();
        if seconds > 0 {
            self.noted += Duration::from_secs(seconds);
            let today = (self.diary.today)();
            self.diary
                .change(|log| log.entry(today).or_default().add(seconds, level));
        }
    }
}

impl Drop for Stretch<'_> {
    fn drop(&mut self) {
        self.note(None);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use jiff::civil::date;
    use opensoni_proto::{DataType, Frame};
    use opensoni_transport::fake::{EmulatorHandle, XM5_FIXTURE};

    use super::*;
    use crate::store::tests::TempDir;
    use crate::testing::{ADDRESS, Owner, wait};

    const MONDAY: Date = date(2026, 12, 21);
    const TUESDAY: Date = date(2026, 12, 22);

    struct Bench<'a> {
        owner: &'a Owner,
        config: watch::Sender<Config>,
        sound: watch::Sender<Option<Sound>>,
        clear: mpsc::UnboundedSender<()>,
        view: watch::Sender<View>,
        today: &'a Cell<Date>,
        file: PathBuf,
    }

    impl Bench<'_> {
        /// Runs `script` next to the log, turned on and starting with `before`. The
        /// app quits when `script` ends. Returns what the file says then.
        async fn run(name: &str, before: &str, script: impl AsyncFnOnce(&Bench)) -> Log {
            let owner = Owner::new();
            let dir = TempDir::new(name);
            let today = Cell::new(MONDAY);
            let (config, configs) = watch::channel(Config {
                listening_log: true,
                ..Config::default()
            });
            let (sound, sounds) = watch::channel(None);
            let (clear, clears) = mpsc::unbounded_channel();
            let bench = Bench {
                owner: &owner,
                config,
                sound,
                clear,
                view: watch::channel(View::default()).0,
                today: &today,
                file: dir.0.join("listening.json"),
            };
            std::fs::write(&bench.file, before).unwrap();
            let diary = Diary {
                headphones: &owner.headphones,
                sound: sounds,
                file: Some(&bench.file),
                today: &|| today.get(),
                view: &bench.view,
            };
            tokio::select! {
                () = diary.keep(configs, clears) => panic!("it ended"),
                () = script(&bench) => {}
            }
            assert_eq!(bench.view.borrow().listening_problem, None);
            serde_json::from_slice(&std::fs::read(&bench.file).unwrap()).unwrap()
        }

        /// Connects headphones that read 72 dB. The XM5 advertises this reading, but
        /// its answer isn't captured yet, so this one is made up.
        async fn connect(&self) -> EmulatorHandle {
            let fixture = format!("{XM5_FIXTURE}\n0e 5a00 5b0048ff");
            self.owner.connect(&fixture).await
        }

        fn play_to(&self, address: Option<&str>) {
            self.sound.send_replace(Some(Sound {
                playing: address.map(str::to_owned).into_iter().collect(),
                ..Sound::default()
            }));
        }

        /// How long the user listened so far, day by day.
        fn seconds(&self) -> Vec<(Date, u64)> {
            seconds(&self.view.borrow().listening)
        }
    }

    fn seconds(log: &Log) -> Vec<(Date, u64)> {
        log.iter().map(|(date, day)| (*date, day.seconds)).collect()
    }

    fn readings(fake: &EmulatorHandle) -> usize {
        let asks = |frame: &Frame| {
            frame.data_type == DataType::DataMdrNo2 && frame.payload == [0x5A, 0x00]
        };
        fake.received().into_iter().filter(asks).count()
    }

    /// The entry in the headphones' operation log for coming off or going back on.
    fn report(fake: &EmulatorHandle, worn: bool) {
        let key: &[u8] = if worn { b"unitWear" } else { b"unitRemove" };
        let length = [key.len() as u8];
        let entry = [&[0xC9, 0x01][..], &length, key, &[0x00, 0x00]].concat();
        fake.notify(DataType::DataMdr, entry);
    }

    #[test]
    fn loudness_averages_by_energy() {
        let mut day = Day::default();
        day.add(60, None);
        assert_eq!((day.seconds, day.loudness), (60, None));
        day.add(60, Some(70));
        day.add(60, Some(80));
        assert_eq!(day.seconds, 180);
        let loudness = day.loudness.unwrap();
        assert_eq!((loudness.seconds, loudness.peak_db), (120, 80));
        // 70 dB hardly adds to 80 dB, so this isn't 75.
        assert!((loudness.average_db - 77.4).abs() < 0.05, "{loudness:?}");
        day.add(60, Some(10));
        assert_eq!(day.loudness.unwrap().peak_db, 80);
    }

    #[tokio::test(start_paused = true)]
    async fn notes_how_long_and_how_loud_something_plays() {
        let log = Bench::run("listening", "{}", async |bench| {
            let fake = bench.connect().await;
            // Through the speakers.
            bench.play_to(None);
            wait(100.0).await;
            assert_eq!(bench.seconds(), []);

            bench.play_to(Some(ADDRESS));
            wait(150.0).await;
            bench.play_to(None);
            wait(0.5).await;
            assert_eq!(bench.seconds(), [(MONDAY, 150)]);
            assert_eq!(readings(&fake), 2);
            // Once more, so nobody takes the last reading for the current one.
            wait(300.0).await;
            assert_eq!(readings(&fake), 3);
            let file = std::fs::metadata(&bench.file).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, 0o600);
        })
        .await;
        assert_eq!(seconds(&log), [(MONDAY, 150)]);
        let loudness = log[&MONDAY].loudness.unwrap();
        assert_eq!((loudness.seconds, loudness.peak_db), (120, 72));
        assert!((loudness.average_db - 72.0).abs() < 0.01, "{loudness:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn not_all_headphones_say_how_loud_they_are() {
        let log = Bench::run("listening-quiet", "{}", async |bench| {
            let _fake = bench.owner.connect(XM5_FIXTURE).await;
            bench.play_to(Some(ADDRESS));
            wait(200.0).await;
        })
        .await;
        assert_eq!(seconds(&log), [(MONDAY, 200)]);
        assert_eq!(log[&MONDAY].loudness, None);
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_bit_counts_however_it_ends() {
        let log = Bench::run("listening-ends", "{}", async |bench| {
            let fake = bench.connect().await;
            bench.play_to(Some(ADDRESS));
            wait(90.0).await;
            bench
                .config
                .send_modify(|config| config.listening_log = false);
            wait(100.0).await;
            assert_eq!(bench.seconds(), [(MONDAY, 90)]);

            bench
                .config
                .send_modify(|config| config.listening_log = true);
            wait(30.0).await;
            fake.disconnect();
            wait(100.0).await;
            assert_eq!(bench.seconds(), [(MONDAY, 120)]);

            let _fake = bench.connect().await;
            wait(45.0).await;
        })
        .await;
        assert_eq!(seconds(&log), [(MONDAY, 165)]);
    }

    #[tokio::test(start_paused = true)]
    async fn adds_to_earlier_days_and_starts_new_ones() {
        let before = r#"{
            "2026-12-20": {"seconds": 5},
            "2026-12-21": {"seconds": 600, "loudness": {"seconds": 60, "average_db": 72.0, "peak_db": 90}}
        }"#;
        let log = Bench::run("listening-days", before, async |bench| {
            let _fake = bench.connect().await;
            bench.play_to(Some(ADDRESS));
            wait(70.0).await;
            bench.today.set(TUESDAY);
            wait(60.0).await;
        })
        .await;
        let sunday = date(2026, 12, 20);
        assert_eq!(seconds(&log), [(sunday, 5), (MONDAY, 660), (TUESDAY, 70)]);
        let loudness = log[&MONDAY].loudness.unwrap();
        assert_eq!((loudness.seconds, loudness.peak_db), (120, 90));
    }

    #[tokio::test(start_paused = true)]
    async fn headphones_on_the_table_do_not_count() {
        let log = Bench::run("listening-worn", "{}", async |bench| {
            let fake = bench.connect().await;
            bench.play_to(Some(ADDRESS));
            // They repeat the last thing that happened before they connected.
            wait(1.0).await;
            report(&fake, false);
            wait(9.0).await;
            report(&fake, true);
            wait(60.0).await;
            report(&fake, false);
            wait(500.0).await;
            assert_eq!(bench.seconds(), [(MONDAY, 70)]);
            report(&fake, true);
            wait(30.0).await;
        })
        .await;
        assert_eq!(seconds(&log), [(MONDAY, 100)]);
    }

    #[tokio::test(start_paused = true)]
    async fn does_nothing_while_it_is_off_except_forget() {
        let before = r#"{"2026-12-20": {"seconds": 5}}"#;
        let log = Bench::run("listening-off", before, async |bench| {
            bench
                .config
                .send_modify(|config| config.listening_log = false);
            let fake = bench.connect().await;
            let sent = fake.received().len();
            bench.play_to(Some(ADDRESS));
            wait(200.0).await;
            assert_eq!(bench.seconds(), [(date(2026, 12, 20), 5)]);
            assert_eq!(fake.received().len(), sent);

            bench.clear.send(()).unwrap();
            wait(0.5).await;
            assert_eq!(bench.seconds(), []);
        })
        .await;
        assert_eq!(log, Log::new());
    }

    #[tokio::test(start_paused = true)]
    async fn says_why_the_log_is_not_saved() {
        let log = Bench::run("listening-unsaved", "{}", async |bench| {
            let _fake = bench.connect().await;
            // Nothing can take the place of a directory.
            std::fs::remove_file(&bench.file).unwrap();
            std::fs::create_dir(&bench.file).unwrap();
            bench.play_to(Some(ADDRESS));
            wait(65.0).await;
            let problem = bench.view.borrow().listening_problem.clone().unwrap();
            assert!(problem.contains("listening.json"), "{problem}");
            std::fs::remove_dir(&bench.file).unwrap();
            wait(60.0).await;
        })
        .await;
        assert_eq!(seconds(&log), [(MONDAY, 125)]);
    }
}
