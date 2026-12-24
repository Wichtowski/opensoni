//! The computer's media players, over their MPRIS interface on D-Bus.

use std::cell::RefCell;
use std::collections::HashMap;

use futures_util::StreamExt;
use futures_util::future::join_all;
use zbus::fdo::DBusProxy;
use zbus::message::Type;
use zbus::proxy::{self, CacheProperties};
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedVariant, Proxy};

use crate::wear::Media;

/// What a media key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
}

/// What the name of every player on the bus starts with.
const PLAYER: &str = "org.mpris.MediaPlayer2.";
/// Not a player itself. It stands for whichever one was active last.
const PLAYERCTLD: &str = "org.mpris.MediaPlayer2.playerctld";
/// Where every player has its controls.
const OBJECT: &str = "/org/mpris/MediaPlayer2";

/// The players on the user's D-Bus session, looked up for every action.
pub struct Session;

impl Media for Session {
    async fn pause(&self) -> Result<Vec<String>, String> {
        Players::connect().await?.pause().await
    }

    async fn resume(&self, players: &[String]) -> Result<(), String> {
        Players::connect().await?.resume(players).await
    }
}

/// Does what media keys normally do, for those that OpenSoni took from the desktop.
pub struct Remote {
    players: Players,
    /// Whose player started or paused last, by their name on the bus.
    latest: RefCell<Option<String>>,
}

impl Remote {
    /// Runs `work` with a remote that keeps up with which player was used last.
    pub async fn with<T>(
        connection: Connection,
        work: impl AsyncFnOnce(&Self) -> T,
    ) -> Result<T, String> {
        let changes = async {
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .path(OBJECT)
                .interface("org.freedesktop.DBus.Properties")
                .member("PropertiesChanged")
                .build()?;
            MessageStream::for_match_rule(rule, &connection, None).await
        };
        let mut changes = changes.await.map_err(|error| error.to_string())?;
        let remote = Self {
            players: Players(connection),
            latest: RefCell::new(None),
        };
        let work = work(&remote);
        tokio::pin!(work);
        loop {
            tokio::select! {
                result = &mut work => return Ok(result),
                Some(Ok(change)) = changes.next() => {
                    if let Some(user) = used_by(&change) {
                        *remote.latest.borrow_mut() = Some(user);
                    }
                }
            }
        }
    }

    /// Hands the key to the player that plays, or else to the one used last.
    pub async fn press(&self, key: Key) -> Result<(), String> {
        let latest = self.latest.borrow().clone();
        let players = self.players.statuses().await?;
        let ranked = players.iter().map(async |(name, status)| {
            let status = match status.as_str() {
                "Playing" => 0,
                "Paused" => 1,
                _ => 2,
            };
            let owner = self.players.owner(name).await;
            (status, owner.is_none() || owner != latest, name)
        });
        let Some((.., name)) = join_all(ranked).await.into_iter().min() else {
            return Ok(());
        };
        let method = match key {
            // Headphones can't tell what plays here, so desktops take it for both.
            Key::Play => "PlayPause",
            Key::Pause => "Pause",
            Key::Stop => "Stop",
            Key::Next => "Next",
            Key::Previous => "Previous",
        };
        // Players refuse keys they have no use for, so nobody waits for an answer.
        let press = async {
            self.players
                .player(name)
                .await?
                .call_noreply(method, &())
                .await
        };
        press.await.map_err(|error| error.to_string())
    }
}

/// Who sent this change, if it says that their player started or paused.
fn used_by(change: &Message) -> Option<String> {
    type Changes = (String, HashMap<String, OwnedVariant>, Vec<String>);
    let body = change.body();
    let (_, properties, _) = body.deserialize::<Changes>().ok()?;
    let status = <&str>::try_from(properties.get("PlaybackStatus")?).ok()?;
    let sender = change.header().sender()?.to_string();
    (status != "Stopped").then_some(sender)
}

struct Players(Connection);

impl Players {
    async fn connect() -> Result<Self, String> {
        crate::bus::session().await.map(Self)
    }

    /// Pauses every player that plays, and returns their names.
    async fn pause(&self) -> Result<Vec<String>, String> {
        let players = self.statuses().await?;
        let playing = players
            .into_iter()
            .filter(|(_, status)| status == "Playing");
        let paused = playing.map(async |(name, _)| {
            self.call(&name, "Pause").await.ok()?;
            Some(name)
        });
        Ok(join_all(paused).await.into_iter().flatten().collect())
    }

    /// Starts these players again if they are still paused. Does nothing when
    /// something else plays by now.
    async fn resume(&self, names: &[String]) -> Result<(), String> {
        let players = self.statuses().await?;
        if players.iter().any(|(_, status)| status == "Playing") {
            return Ok(());
        }
        let paused = players
            .iter()
            .filter(|(name, status)| status == "Paused" && names.contains(name));
        join_all(paused.map(|(name, _)| self.call(name, "Play"))).await;
        Ok(())
    }

    /// Every player's name and `PlaybackStatus`. One that doesn't answer is left out.
    async fn statuses(&self) -> Result<Vec<(String, String)>, String> {
        let names = async { DBusProxy::new(&self.0).await?.list_names().await };
        let names = names.await.map_err(|error| error.to_string())?;
        let players = names
            .iter()
            .map(|name| name.as_str())
            .filter(|name| name.starts_with(PLAYER) && *name != PLAYERCTLD);
        let statuses = players.map(async |name| {
            let player = self.player(name).await.ok()?;
            let status = player.get_property("PlaybackStatus").await.ok()?;
            Some((name.to_owned(), status))
        });
        Ok(join_all(statuses).await.into_iter().flatten().collect())
    }

    /// The name of the connection behind a player's name.
    async fn owner(&self, name: &str) -> Option<String> {
        let bus = DBusProxy::new(&self.0).await.ok()?;
        let owner = bus.get_name_owner(name.try_into().ok()?).await.ok()?;
        Some(owner.to_string())
    }

    async fn call(&self, name: &str, method: &str) -> zbus::Result<()> {
        self.player(name).await?.call(method, &()).await
    }

    async fn player<'a>(&self, name: &'a str) -> zbus::Result<Proxy<'a>> {
        proxy::Builder::new(&self.0)
            .destination(name)
            .path(OBJECT)
            .interface("org.mpris.MediaPlayer2.Player")
            // Asked once, so there is nothing to keep up to date.
            .cache_properties(CacheProperties::No)
            .build()
            .await
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::private_bus::PrivateBus;

    /// A media player that does what it's told, and its `PlaybackStatus`.
    struct Player(Status);

    pub type Status = Arc<Mutex<&'static str>>;

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Player {
        fn play(&self) {
            *self.0.lock().unwrap() = "Playing";
        }

        fn pause(&self) {
            *self.0.lock().unwrap() = "Paused";
        }

        fn play_pause(&self) {
            let mut status = self.0.lock().unwrap();
            *status = if *status == "Playing" {
                "Paused"
            } else {
                "Playing"
            };
        }

        fn stop(&self) {
            *self.0.lock().unwrap() = "Stopped";
        }

        /// Notes the key in place of a status, to see who got it.
        fn next(&self) {
            *self.0.lock().unwrap() = "Next";
        }

        fn previous(&self) {
            *self.0.lock().unwrap() = "Previous";
        }

        #[zbus(property)]
        fn playback_status(&self) -> String {
            self.0.lock().unwrap().to_string()
        }
    }

    /// One that never answers.
    struct Hung;

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Hung {
        #[zbus(property)]
        async fn playback_status(&self) -> String {
            std::future::pending().await
        }
    }

    /// Takes forever to find its next episode, and can't stop.
    struct Stubborn;

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Stubborn {
        async fn next(&self) {
            std::future::pending().await
        }

        #[zbus(property)]
        fn playback_status(&self) -> String {
            "Playing".into()
        }
    }

    fn name(player: &str) -> String {
        format!("org.mpris.MediaPlayer2.{player}")
    }

    /// Several players, each with a connection of its own like real ones.
    pub struct Room {
        pub bus: PrivateBus,
        connections: Vec<Connection>,
    }

    impl Room {
        pub fn new(test: &str) -> Option<Self> {
            let bus = PrivateBus::start(test)?;
            let connections = Vec::new();
            Some(Self { bus, connections })
        }

        async fn add(&mut self, player: &str, interface: impl zbus::object_server::Interface) {
            let connection = self.bus.connect().await;
            let server = connection.object_server();
            server
                .at("/org/mpris/MediaPlayer2", interface)
                .await
                .unwrap();
            connection.request_name(name(player)).await.unwrap();
            self.connections.push(connection);
        }

        pub async fn player(&mut self, player: &str, status: &'static str) -> Status {
            let state = Arc::new(Mutex::new(status));
            self.add(player, Player(state.clone())).await;
            state
        }

        async fn players(&self) -> Players {
            Players(self.bus.connect().await)
        }

        /// What a click in the player's own window does. Returns once everyone knows.
        async fn click(&self, player: usize, status: &'static str) {
            let server = self.connections[player].object_server();
            let object = server
                .interface::<_, Player>("/org/mpris/MediaPlayer2")
                .await
                .unwrap();
            let player = object.get().await;
            *player.0.lock().unwrap() = status;
            player
                .playback_status_changed(object.signal_emitter())
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        async fn remote(&self, script: impl AsyncFnOnce(&Remote)) {
            let connection = self.bus.connect().await;
            Remote::with(connection, script).await.unwrap();
        }
    }

    pub fn status(player: &Status) -> &'static str {
        *player.lock().unwrap()
    }

    #[tokio::test]
    async fn pauses_what_plays_and_starts_only_that_again() {
        let Some(mut room) = Room::new("media") else {
            return;
        };
        let spotify = room.player("spotify", "Playing").await;
        let firefox = room.player("firefox.instance_1_23", "Playing").await;
        let vlc = room.player("vlc", "Paused").await;
        let mpv = room.player("mpv", "Stopped").await;
        // Hands everything to the player that was active last.
        let playerctld = room.player("playerctld", "Playing").await;

        let players = room.players().await;
        let mut paused = players.pause().await.unwrap();
        paused.sort();
        assert_eq!(paused, [name("firefox.instance_1_23"), name("spotify")]);
        assert_eq!((status(&spotify), status(&firefox)), ("Paused", "Paused"));
        assert_eq!((status(&vlc), status(&mpv)), ("Paused", "Stopped"));
        assert_eq!(status(&playerctld), "Playing");

        players.resume(&paused).await.unwrap();
        assert_eq!((status(&spotify), status(&firefox)), ("Playing", "Playing"));
        assert_eq!((status(&vlc), status(&mpv)), ("Paused", "Stopped"));
    }

    #[tokio::test]
    async fn starts_nothing_the_user_dealt_with_meanwhile() {
        let Some(mut room) = Room::new("media-moved-on") else {
            return;
        };
        let spotify = room.player("spotify", "Playing").await;
        let vlc = room.player("vlc", "Paused").await;
        let players = room.players().await;
        let paused = players.pause().await.unwrap();

        // A film on the speakers, say.
        *vlc.lock().unwrap() = "Playing";
        players.resume(&paused).await.unwrap();
        assert_eq!(status(&spotify), "Paused");

        *vlc.lock().unwrap() = "Paused";
        *spotify.lock().unwrap() = "Stopped";
        players.resume(&paused).await.unwrap();
        assert_eq!(status(&spotify), "Stopped");
    }

    #[tokio::test]
    async fn a_player_that_hangs_does_not_hold_up_the_others() {
        let Some(mut room) = Room::new("media-hung") else {
            return;
        };
        room.add("hung", Hung).await;
        let spotify = room.player("spotify", "Playing").await;
        let limit = Duration::from_millis(300);
        let players = Players(room.bus.connect_with_timeout(limit).await);
        assert_eq!(players.pause().await.unwrap(), [name("spotify")]);
        assert_eq!(status(&spotify), "Paused");
    }
    /// Waits for a key that nobody confirms.
    pub async fn until(player: &Status, expected: &str) {
        for _ in 0..200 {
            if status(player) == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it's still {}", status(player));
    }

    #[tokio::test]
    async fn a_key_is_for_the_player_that_plays() {
        let Some(mut room) = Room::new("remote") else {
            return;
        };
        let firefox = room.player("firefox.instance_1_23", "Paused").await;
        let spotify = room.player("spotify", "Playing").await;
        let vlc = room.player("vlc", "Stopped").await;
        let playerctld = room.player("playerctld", "Playing").await;
        room.remote(async |remote| {
            for (key, expected) in [
                (Key::Pause, "Paused"),
                (Key::Stop, "Stopped"),
                (Key::Next, "Next"),
                (Key::Previous, "Previous"),
            ] {
                *spotify.lock().unwrap() = "Playing";
                remote.press(key).await.unwrap();
                until(&spotify, expected).await;
            }
            // The headphones can't tell what plays, so to them `Play` means both.
            *spotify.lock().unwrap() = "Playing";
            remote.press(Key::Play).await.unwrap();
            until(&spotify, "Paused").await;
        })
        .await;
        assert_eq!(
            (status(&firefox), status(&vlc), status(&playerctld)),
            ("Paused", "Stopped", "Playing")
        );
    }

    #[tokio::test]
    async fn when_nothing_plays_a_key_is_for_the_player_used_last() {
        let Some(mut room) = Room::new("remote-last") else {
            return;
        };
        let players = [
            room.player("celluloid", "Paused").await,
            room.player("firefox.instance_1_23", "Paused").await,
            room.player("spotify", "Paused").await,
        ];
        room.remote(async |remote| {
            // Wherever the bus lists them, one of these isn't the first.
            for used in [1, 2, 0] {
                room.click(used, "Playing").await;
                room.click(used, "Paused").await;
                remote.press(Key::Play).await.unwrap();
                until(&players[used], "Playing").await;
                assert_eq!(
                    players.iter().filter(|it| status(it) == "Playing").count(),
                    1
                );
                *players[used].lock().unwrap() = "Paused";
            }

            // Its window is closed. Any other paused one is better than nothing.
            let celluloid = name("celluloid");
            room.connections[0].release_name(celluloid).await.unwrap();
            remote.press(Key::Play).await.unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(status(&players[0]), "Paused");
            assert_eq!(
                players.iter().filter(|it| status(it) == "Playing").count(),
                1
            );
        })
        .await;
    }

    /// Desktops ignore that too. Nor may a key wait for such a player.
    #[tokio::test]
    async fn a_player_may_refuse_a_key() {
        let Some(mut room) = Room::new("remote-refused") else {
            return;
        };
        room.add("podcasts", Stubborn).await;
        room.remote(async |remote| {
            let pressed = remote.press(Key::Next);
            let pressed = tokio::time::timeout(Duration::from_secs(1), pressed).await;
            assert_eq!(pressed, Ok(Ok(())));
            assert_eq!(remote.press(Key::Stop).await, Ok(()));
        })
        .await;
    }

    #[tokio::test]
    async fn without_players_a_key_does_nothing() {
        let Some(room) = Room::new("remote-none") else {
            return;
        };
        room.remote(async |remote| remote.press(Key::Next).await.unwrap())
            .await;
    }
}
