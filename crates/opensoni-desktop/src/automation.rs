//! Runs the features on their own thread, between the desktop and the headphones.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::config::{Config, Gesture};
use crate::foreground::{self, Source};
use crate::headphones::Headphones;
use crate::listening::{self, Diary, Log};
use crate::pipewire::{self, Sound};
use crate::profiles::{Active, Change, Engine, Restore};
use crate::{apps, gestures, media, store, wear};

/// How many recently focused apps to offer for a new profile.
const RECENT_APPS: usize = 8;

/// How long to wait before starting a watcher again that failed.
const RETRY_DELAY: Duration = Duration::from_secs(30);
/// A watcher that lasts this long works.
const WORKS_AFTER: Duration = Duration::from_secs(2);
/// How long quitting may take while the headphones are being put back.
const QUIT_LIMIT: Duration = Duration::from_secs(5);

/// What the app shows about automation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The profile in charge.
    pub active: Option<Active>,
    /// Apps that had the focus lately, newest first, to pick a profile's app from.
    pub recent_apps: Vec<String>,
    /// What to call the apps, by ID.
    app_names: BTreeMap<String, String>,
    /// The last thing that went wrong with a profile.
    pub profile_problem: Option<String>,
    /// Why nobody knows which app has the focus, so app profiles can't work.
    pub focus_problem: Option<String>,
    /// The apps that record from a microphone.
    pub recording: Vec<String>,
    /// Why nobody knows what records or plays.
    pub sound_problem: Option<String>,
    /// Why taking the headphones off doesn't pause anything.
    pub wear_problem: Option<String>,
    /// The app in front. Only known while app profiles are on.
    pub foreground: Option<String>,
    /// The last gesture the headphones made.
    pub last_gesture: Option<Gesture>,
    /// What went wrong with the last gesture, or why there won't be any.
    pub gesture_problem: Option<String>,
    /// Whether `mpris-proxy` runs, which may get all gestures before OpenSoni does.
    pub gesture_rival: bool,
    /// How much the user listened, day by day. Also there while the log is off.
    pub listening: Log,
    /// Why the listening log isn't saved.
    pub listening_problem: Option<String>,
}

impl View {
    /// What to call an app: its name, or else its ID.
    pub fn app_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.app_names.get(id).map_or(id, String::as_str)
    }
}

/// What the app hands over to start automation.
pub struct Setup {
    pub headphones: Headphones,
    pub config: Config,
    /// OpenSoni's own app ID, whose window never ends a profile.
    pub own_window: &'static str,
    /// Where to note what still has to be put back on the headphones.
    pub restore_file: Option<PathBuf>,
    /// Where to keep the listening log.
    pub listening_file: Option<PathBuf>,
}

/// The app's side: settings go in, and what to show comes out.
pub struct Link {
    pub config: watch::Sender<Config>,
    pub view: watch::Receiver<View>,
    /// Empties the listening log.
    pub clear_listening: mpsc::UnboundedSender<()>,
}

/// The automation thread, for as long as the app runs.
pub struct Automation {
    quit: watch::Sender<bool>,
    finished: std::sync::mpsc::Receiver<()>,
}

impl Automation {
    pub fn start(setup: Setup) -> io::Result<(Self, Link)> {
        let (config, config_updates) = watch::channel(setup.config.clone());
        let (view, view_updates) = watch::channel(View::default());
        let (clear_listening, clear) = mpsc::unbounded_channel();
        let automation = Self::spawn(|quit| run(setup, config_updates, clear, view, quit))?;
        let link = Link {
            config,
            view: view_updates,
            clear_listening,
        };
        Ok((automation, link))
    }

    /// Ends every feature and puts the headphones back as they were. Gives up
    /// after a few seconds; what is left then gets repaired at the next start.
    pub fn quit(self) {
        self.quit_within(QUIT_LIMIT);
    }

    fn quit_within(self, limit: Duration) {
        self.quit.send_replace(true);
        // Nothing is ever sent: the thread's end closes the channel.
        let _ = self.finished.recv_timeout(limit);
    }

    /// Runs `work` on a thread of its own until it ends.
    fn spawn<F>(work: impl FnOnce(watch::Receiver<bool>) -> F + Send + 'static) -> io::Result<Self>
    where
        F: Future<Output = ()>,
    {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (quit, quitting) = watch::channel(false);
        let (finishing, finished) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("opensoni-automation".into())
            .spawn(move || {
                runtime.block_on(work(quitting));
                drop(finishing);
            })?;
        Ok(Self { quit, finished })
    }
}

/// Everything automation does, until the app quits.
async fn run(
    setup: Setup,
    config: watch::Receiver<Config>,
    clear_listening: mpsc::UnboundedReceiver<()>,
    view: watch::Sender<View>,
    quit: watch::Receiver<bool>,
) {
    let (focus, focus_changes) = mpsc::unbounded_channel();
    let (sound, sound_changes) = watch::channel(None);
    let wear = wear::run(
        &setup.headphones,
        config.clone(),
        sound_changes.clone(),
        media::Session,
        |problem| view.send_modify(|view| view.wear_problem = problem),
    );
    let gestures = gestures::run(&setup.headphones, config.clone(), &view);
    let diary = Diary {
        headphones: &setup.headphones,
        sound: sound_changes.clone(),
        file: setup.listening_file.as_deref(),
        today: &listening::today,
        view: &view,
    };
    let profiles = run_profiles(
        ProfileInputs {
            headphones: setup.headphones.clone(),
            config: config.clone(),
            focus: focus_changes,
            sound: sound_changes,
            app_name: apps::name,
            quit,
            restore_file: setup.restore_file,
        },
        setup.own_window,
        view.clone(),
    );
    tokio::select! {
        () = profiles => {}
        () = watch_focus(config.clone(), focus, &view) => {}
        () = watch_sound(config.clone(), &sound, &view) => {}
        () = wear => {}
        () = gestures => {}
        () = diary.keep(config.clone(), clear_listening) => {}
    }
}

/// Follows the focus while app profiles are on.
async fn watch_focus(
    config: watch::Receiver<Config>,
    focus: foreground::Sender,
    view: &watch::Sender<View>,
) {
    let watcher = async || {
        let reason = match find_source().await {
            Ok(source) => source.follow(&focus).await,
            Err(reason) => reason,
        };
        let _ = focus.send(None);
        reason
    };
    supervise(
        config,
        |config| config.app_profiles.enabled,
        async || find_source().await.map(drop),
        watcher,
        |problem| view.send_modify(|view| view.focus_problem = problem),
    )
    .await;
}

/// Follows what records and plays while a feature needs to know.
async fn watch_sound(
    config: watch::Receiver<Config>,
    sound: &watch::Sender<Option<Sound>>,
    view: &watch::Sender<View>,
) {
    /// Nobody knows any more, so nothing may depend on the last report.
    struct Forget<'a>(&'a watch::Sender<Option<Sound>>);

    impl Drop for Forget<'_> {
        fn drop(&mut self) {
            self.0.send_replace(None);
        }
    }

    let watcher = async || {
        let _forget = Forget(sound);
        pipewire::follow(sound).await
    };
    let needed = |config: &Config| {
        config.call_profile.enabled || config.pause_when_taken_off || config.listening_log
    };
    supervise(
        config,
        needed,
        async || Ok(()),
        watcher,
        |problem| view.send_modify(|view| view.sound_problem = problem),
    )
    .await;
}

async fn find_source() -> Result<Source, String> {
    tokio::task::spawn_blocking(Source::find)
        .await
        .map_err(|error| error.to_string())?
}

/// Runs a desktop watcher while a feature needs it, and again a while after it
/// failed. `problem` gets the reason, or `None` once the watcher works. While
/// nobody needs it, that is whatever `check` says stands in the way.
async fn supervise(
    mut config: watch::Receiver<Config>,
    needed: impl Fn(&Config) -> bool,
    check: impl AsyncFn() -> Result<(), String>,
    watcher: impl AsyncFn() -> String,
    problem: impl Fn(Option<String>),
) {
    let keep_checking = async || {
        while let Err(reason) = check().await {
            problem(Some(reason));
            tokio::time::sleep(RETRY_DELAY).await;
        }
        problem(None);
        std::future::pending().await
    };
    let keep_running = async || {
        loop {
            let work = watcher();
            tokio::pin!(work);
            let reason = tokio::select! {
                reason = &mut work => reason,
                () = tokio::time::sleep(WORKS_AFTER) => {
                    problem(None);
                    work.await
                }
            };
            problem(Some(reason));
            tokio::time::sleep(RETRY_DELAY).await;
        }
    };
    loop {
        tokio::select! {
            biased;
            wanted = config.wait_for(&needed) => {
                if wanted.is_err() {
                    break;
                }
            }
            () = keep_checking() => {}
        }
        tokio::select! {
            () = keep_running() => {}
            _ = config.wait_for(|config| !needed(config)) => {}
        }
    }
    // The app is gone. The profiles still have things to put back.
    std::future::pending().await
}

/// What the profile task listens to.
pub struct ProfileInputs {
    pub headphones: Headphones,
    pub config: watch::Receiver<Config>,
    /// The app whose window has the focus, after every change.
    pub focus: mpsc::UnboundedReceiver<Option<String>>,
    pub sound: watch::Receiver<Option<Sound>>,
    /// Finds out what the app with an ID is called.
    pub app_name: fn(&str) -> Option<String>,
    /// Turns `true` when the app is about to quit.
    pub quit: watch::Receiver<bool>,
    /// Where to note what still has to be put back.
    pub restore_file: Option<PathBuf>,
}

/// Applies profiles until the app quits, then puts everything back and returns.
pub async fn run_profiles(inputs: ProfileInputs, own_window: &str, view: watch::Sender<View>) {
    let ProfileInputs {
        mut headphones,
        mut config,
        mut focus,
        mut sound,
        app_name,
        mut quit,
        restore_file,
    } = inputs;
    let mut saved = Restore::new();
    if let Some(path) = &restore_file {
        let (restore, problem) = store::load(path);
        saved = restore;
        if let Some(problem) = problem {
            eprintln!("OpenSoni: {problem}");
        }
    }
    let mut engine = Engine::new(
        config.borrow_and_update().clone(),
        saved.clone(),
        own_window,
    );
    let recording = |sound: &Option<Sound>| {
        let sound = sound.as_ref();
        sound.map_or_else(Vec::new, |sound| sound.recording.clone())
    };
    engine.microphone(
        !recording(&sound.borrow_and_update()).is_empty(),
        Instant::now(),
    );

    let mut active = None;
    let mut problems = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut quitting = false;
    loop {
        engine.status(&headphones.status.borrow_and_update());
        loop {
            let change = engine.poll(Instant::now());
            // On disk before the headphones change, in case this is the last thing we do.
            if *engine.restore() != saved
                && let Some(path) = &restore_file
            {
                saved = engine.restore().clone();
                if let Err(error) = store::save(path, &saved) {
                    eprintln!("OpenSoni: could not save {}: {error}", path.display());
                }
            }
            if engine.active() != active {
                active = engine.active();
                problems.clear();
            }
            let (Some(change), Some(address)) = (change, engine.address()) else {
                break;
            };
            let (written, problem) = headphones.change(address, change).await;
            engine.status(&headphones.status.borrow_and_update());
            engine.finished(written, Instant::now());
            match problem {
                Some(problem) => problems.insert(setting(change), problem),
                None => problems.remove(setting(change)),
            };
        }
        let foreground = engine.foreground().map(str::to_owned);
        let recorders = recording(&sound.borrow());
        let profiles = config.borrow().app_profiles.apps.clone();
        let apps = profiles.into_iter().map(|profile| profile.app);
        for app in apps.chain(foreground.clone()) {
            // Only once, since it can take reading every desktop entry there is.
            names
                .entry(app)
                .or_insert_with_key(|app| app_name(app).unwrap_or_else(|| app.clone()));
        }
        view.send_if_modified(|view| {
            let before = view.clone();
            view.active = active.clone();
            view.app_names.clone_from(&names);
            view.recording = recorders;
            view.profile_problem = problems
                .iter()
                .map(|(setting, problem)| format!("The {setting} wasn't changed: {problem}"))
                .next();
            if let Some(app) = &foreground {
                view.recent_apps.retain(|recent| recent != app);
                view.recent_apps.insert(0, app.clone());
                view.recent_apps.truncate(RECENT_APPS);
            }
            view.foreground = foreground;
            *view != before
        });
        if quitting {
            return;
        }

        let deadline = engine.deadline();
        tokio::select! {
            Ok(()) = headphones.status.changed() => {}
            Ok(()) = config.changed() => engine.configure(config.borrow_and_update().clone()),
            Some(app) = focus.recv() => engine.focus(app, Instant::now()),
            Ok(()) = sound.changed() => {
                let recorders = recording(&sound.borrow_and_update());
                engine.microphone(!recorders.is_empty(), Instant::now());
            }
            // Also when the app is gone without a word.
            _ = quit.changed() => {
                engine.quit();
                quitting = true;
            }
            () = async {
                match deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending().await,
                }
            } => {}
        }
    }
}

fn setting(change: Change) -> &'static str {
    match change {
        Change::Noise(_) => "noise mode",
        Change::EqPreset(_) => "equaliser",
    }
}

#[cfg(test)]
mod tests;
