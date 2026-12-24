//! The computer's media players, over their MPRIS interface on D-Bus.

use futures_util::future::join_all;
use zbus::fdo::DBusProxy;
use zbus::proxy::{self, CacheProperties};
use zbus::{Connection, Proxy};

use crate::wear::Media;

/// What the name of every player on the bus starts with.
const PLAYER: &str = "org.mpris.MediaPlayer2.";
/// Not a player itself. It stands for whichever one was active last.
const PLAYERCTLD: &str = "org.mpris.MediaPlayer2.playerctld";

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

    async fn call(&self, name: &str, method: &str) -> zbus::Result<()> {
        self.player(name).await?.call(method, &()).await
    }

    async fn player<'a>(&self, name: &'a str) -> zbus::Result<Proxy<'a>> {
        proxy::Builder::new(&self.0)
            .destination(name)
            .path("/org/mpris/MediaPlayer2")
            .interface("org.mpris.MediaPlayer2.Player")
            // Asked once, so there is nothing to keep up to date.
            .cache_properties(CacheProperties::No)
            .build()
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::private_bus::PrivateBus;

    /// A media player that does what it's told, and its `PlaybackStatus`.
    struct Player(Arc<Mutex<&'static str>>);

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Player {
        fn play(&self) {
            *self.0.lock().unwrap() = "Playing";
        }

        fn pause(&self) {
            *self.0.lock().unwrap() = "Paused";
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

    fn name(player: &str) -> String {
        format!("org.mpris.MediaPlayer2.{player}")
    }

    /// Several players, each with a connection of its own like real ones.
    struct Room {
        bus: PrivateBus,
        connections: Vec<Connection>,
    }

    impl Room {
        fn new(test: &str) -> Option<Self> {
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

        async fn player(&mut self, player: &str, status: &'static str) -> Arc<Mutex<&'static str>> {
            let state = Arc::new(Mutex::new(status));
            self.add(player, Player(state.clone())).await;
            state
        }

        async fn players(&self) -> Players {
            Players(self.bus.connect().await)
        }
    }

    fn status(player: &Arc<Mutex<&'static str>>) -> &'static str {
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
}
