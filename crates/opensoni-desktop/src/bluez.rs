//! Media keys straight from the headphones, handed over by BlueZ.
//!
//! BlueZ offers every key to a registered media player before the desktop gets to
//! see it, and only if the player says it can do what the key asks for. OpenSoni
//! registers as such a player for the keys that gestures need, so every other key
//! keeps its usual way. That takes no access to input devices.

use std::collections::HashMap;
use std::fs::DirEntry;

use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use zbus::fdo::{DBusProxy, ManagedObjects, ObjectManagerProxy};
use zbus::message::Header;
use zbus::names::BusName;
use zbus::{Connection, ObjectPath, OwnedVariant, Proxy, Variant};

use crate::config::{Actions, Gesture};
use crate::gestures::Press;
use crate::media::Key;

const BLUEZ: &str = "org.bluez";
/// Where BlueZ finds our player, and the interface it calls there.
const PATH: ObjectPath<'static> =
    ObjectPath::from_static_str_unchecked("/io/github/opensoni/Gestures");
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// The keys that gestures need.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub play_pause: bool,
    pub next: bool,
    pub previous: bool,
}

impl From<&Actions> for Keys {
    fn from(actions: &Actions) -> Self {
        let either = |once, twice| actions.contains_key(&once) || actions.contains_key(&twice);
        Self {
            play_pause: either(Gesture::PlayPause, Gesture::PlayPauseTwice),
            next: either(Gesture::Next, Gesture::NextTwice),
            previous: either(Gesture::Previous, Gesture::PreviousTwice),
        }
    }
}

/// Sends the `wanted` keys that the headphones with this address press to `presses`,
/// until something goes wrong. Returns what that was.
pub async fn receive(
    connection: Connection,
    address: &str,
    mut wanted: watch::Receiver<Keys>,
    presses: &mpsc::UnboundedSender<Press>,
) -> String {
    let keys = *wanted.borrow_and_update();
    // There's nothing to unregister: BlueZ does that when the connection closes.
    if let Err(reason) = register(&connection, address, keys, presses.clone()).await {
        return reason;
    }
    while wanted.changed().await.is_ok() {
        let interface = "org.freedesktop.DBus.Properties";
        let abilities = abilities(*wanted.borrow_and_update());
        let changes = (PLAYER, abilities, Vec::<&str>::new());
        let told = connection
            .emit_signal(
                None::<BusName>,
                PATH,
                interface,
                "PropertiesChanged",
                &changes,
            )
            .await;
        if let Err(error) = told {
            return format!("The D-Bus system bus: {error}");
        }
    }
    std::future::pending().await
}

/// Whether BlueZ's own `mpris-proxy` runs. BlueZ gives all keys to the player that
/// registered first, so if that one did, no gesture arrives here.
pub fn has_rival() -> bool {
    let name = |process: DirEntry| std::fs::read_to_string(process.path().join("comm"));
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return false;
    };
    let mut names = processes.flatten().flat_map(name);
    names.any(|name| name.trim_end() == "mpris-proxy")
}

async fn register(
    connection: &Connection,
    address: &str,
    keys: Keys,
    presses: mpsc::UnboundedSender<Press>,
) -> Result<(), String> {
    let look_up = async {
        let bus = DBusProxy::new(connection).await?;
        let bluez = bus.get_name_owner(BLUEZ.try_into()?).await?;
        let objects = ObjectManagerProxy::new(connection, BLUEZ, "/").await?;
        Ok((bluez, objects.get_managed_objects().await?))
    };
    let (bluez, objects) = look_up
        .await
        .map_err(|error: zbus::Error| format!("BlueZ doesn't answer: {error}"))?;
    let adapter = adapter(&objects, address).ok_or("BlueZ doesn't know these headphones")?;

    let hand_over = async {
        let bluez = bluez.to_string();
        let player = Player { bluez, presses };
        connection.object_server().at(PATH, player).await?;
        let mut properties = abilities(keys);
        properties.insert("Identity", "OpenSoni".into());
        Proxy::new(connection, BLUEZ, adapter, "org.bluez.Media1")
            .await?
            .call("RegisterPlayer", &(PATH, properties))
            .await
    };
    hand_over
        .await
        .map_err(|error: zbus::Error| format!("BlueZ doesn't hand over media keys: {error}"))
}

/// The adapter these headphones are connected to. They may be paired with several.
fn adapter<'a>(objects: &'a ManagedObjects, address: &str) -> Option<&'a ObjectPath<'a>> {
    let device = objects
        .values()
        .filter_map(|interfaces| interfaces.get("org.bluez.Device1"))
        .find(|device| {
            property::<&str>(device, "Address").is_some_and(|it| it.eq_ignore_ascii_case(address))
                && property(device, "Connected") == Some(true)
        })?;
    property(device, "Adapter")
}

fn property<'a, T: TryFrom<&'a OwnedVariant>>(
    properties: &'a HashMap<String, OwnedVariant>,
    name: &str,
) -> Option<T> {
    T::try_from(properties.get(name)?).ok()
}

/// What our player says it can do. BlueZ keeps every other key for the desktop.
fn abilities(keys: Keys) -> HashMap<&'static str, Variant<'static>> {
    HashMap::from([
        ("CanControl", (keys != Keys::default()).into()),
        ("CanPlay", keys.play_pause.into()),
        ("CanPause", keys.play_pause.into()),
        ("CanGoNext", keys.next.into()),
        ("CanGoPrevious", keys.previous.into()),
    ])
}

/// The media player that BlueZ sees.
struct Player {
    /// BlueZ's own name on the bus.
    bluez: String,
    presses: mpsc::UnboundedSender<Press>,
}

impl Player {
    fn press(&self, key: Key, header: &Header<'_>) {
        // Any program can call us, but only BlueZ knows what the headphones send.
        if header.sender().is_some_and(|sender| *sender == *self.bluez) {
            let at = Instant::now();
            let _ = self.presses.send(Press { key, at });
        }
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self, #[zbus(header)] header: Header<'_>) {
        self.press(Key::Play, &header);
    }

    fn pause(&self, #[zbus(header)] header: Header<'_>) {
        self.press(Key::Pause, &header);
    }

    fn stop(&self, #[zbus(header)] header: Header<'_>) {
        self.press(Key::Stop, &header);
    }

    fn next(&self, #[zbus(header)] header: Header<'_>) {
        self.press(Key::Next, &header);
    }

    fn previous(&self, #[zbus(header)] header: Header<'_>) {
        self.press(Key::Previous, &header);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use futures_util::StreamExt;
    use zbus::fdo::ObjectManager;
    use zbus::{MatchRule, MessageStream, OwnedObjectPath};

    use super::*;
    use crate::private_bus::PrivateBus;
    use crate::store::tests::TempDir;
    use crate::testing::ADDRESS;

    /// A media player that BlueZ knows, and which of the `Can…` flags it has set.
    struct Registered {
        owner: String,
        path: OwnedObjectPath,
        flags: HashMap<String, bool>,
    }

    impl Registered {
        fn update(&mut self, properties: HashMap<String, OwnedVariant>) {
            let flags = properties
                .into_iter()
                .filter_map(|(name, value)| Some((name, bool::try_from(value).ok()?)));
            self.flags.extend(flags);
        }
    }

    type Players = Arc<Mutex<Vec<Registered>>>;

    /// As much of BlueZ as this needs, with its own rules for who gets a key
    /// (`profiles/audio/media.c` in BlueZ 5.72).
    pub struct Bluez {
        connection: Connection,
        players: Players,
    }

    impl Bluez {
        /// Has two adapters. The headphones are paired with both, and connected
        /// to the second one.
        pub async fn start(bus: &PrivateBus) -> Self {
            let connection = bus.connect().await;
            let players = Players::default();
            let server = connection.object_server();
            server.at("/", ObjectManager).await.unwrap();
            for (adapter, connected) in [("hci0", false), ("hci1", true)] {
                let adapter = format!("/org/bluez/{adapter}");
                let device = Device {
                    adapter: OwnedObjectPath::try_from(adapter.clone()).unwrap(),
                    connected,
                };
                let path = format!("{adapter}/dev_AA_BB_CC_DD_EE_FF");
                server.at(path, device).await.unwrap();
                let players = connected.then(|| players.clone());
                server.at(adapter, Media(players)).await.unwrap();
            }
            tokio::spawn(follow_players(connection.clone(), players.clone()));
            connection.request_name("org.bluez").await.unwrap();
            Self {
                connection,
                players,
            }
        }

        /// The keys that go to the player. The desktop gets all others.
        fn taken(&self) -> Vec<&'static str> {
            let players = self.players.lock().unwrap();
            // BlueZ only ever asks the first one.
            let Some(player) = players.first() else {
                return Vec::new();
            };
            let can = |flag| player.flags.get(flag) == Some(&true);
            [
                ("Next", "CanGoNext"),
                ("Pause", "CanPause"),
                ("Play", "CanPlay"),
                ("Previous", "CanGoPrevious"),
                ("Stop", "CanControl"),
            ]
            .into_iter()
            .filter(|(_, flag)| can("CanControl") && can(flag))
            .map(|(key, _)| key)
            .collect()
        }

        pub async fn until_taken(&self, keys: &[&str]) {
            self.until(|| self.taken() == keys).await;
        }

        /// Until no player is registered any more.
        pub async fn until_gone(&self) {
            self.until(|| self.players.lock().unwrap().is_empty()).await;
        }

        async fn until(&self, done: impl Fn() -> bool) {
            for _ in 0..500 {
                if done() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("waited too long, and BlueZ hands over {:?}", self.taken());
        }

        /// The player's object, for calls from this connection.
        async fn player(&self, connection: &Connection) -> Proxy<'static> {
            let (owner, path) = {
                let players = self.players.lock().unwrap();
                (players[0].owner.clone(), players[0].path.clone())
            };
            Proxy::new(connection, owner, path, "org.mpris.MediaPlayer2.Player")
                .await
                .unwrap()
        }

        pub async fn press(&self, key: &str) {
            assert!(self.taken().contains(&key), "the desktop gets {key}");
            let player = self.player(&self.connection).await;
            player.call_noreply(key, &()).await.unwrap();
        }
    }

    /// Keeps up with what players say they can do, and forgets those that are gone.
    async fn follow_players(connection: Connection, players: Players) {
        let changes = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .member("PropertiesChanged")
            .build()
            .unwrap();
        let mut changes = MessageStream::for_match_rule(changes, &connection, None)
            .await
            .unwrap();
        let bus = DBusProxy::new(&connection).await.unwrap();
        let mut owners = bus.receive_name_owner_changed().await.unwrap();
        loop {
            tokio::select! {
                Some(Ok(change)) = changes.next() => {
                    let header = change.header();
                    let body = change.body();
                    let (interface, properties, _): (
                        String,
                        HashMap<String, OwnedVariant>,
                        Vec<String>,
                    ) = body.deserialize().unwrap();
                    assert_eq!(interface, "org.mpris.MediaPlayer2.Player");
                    let mut players = players.lock().unwrap();
                    let player = players.iter_mut().find(|player| {
                        header.sender().is_some_and(|sender| *sender == *player.owner)
                            && header.path().is_some_and(|path| *path == *player.path)
                    });
                    if let Some(player) = player {
                        player.update(properties);
                    }
                }
                Some(change) = owners.next() => {
                    let change = change.args().unwrap();
                    if change.new_owner().is_none() {
                        let mut players = players.lock().unwrap();
                        players.retain(|player| *change.name() != *player.owner);
                    }
                }
                else => return,
            }
        }
    }

    /// `None` is an adapter without audio.
    struct Media(Option<Players>);

    #[zbus::interface(name = "org.bluez.Media1")]
    impl Media {
        fn register_player(
            &self,
            player: OwnedObjectPath,
            properties: HashMap<String, OwnedVariant>,
            #[zbus(header)] header: Header<'_>,
        ) -> zbus::fdo::Result<()> {
            let Some(players) = &self.0 else {
                return Err(zbus::fdo::Error::NotSupported("Not supported".into()));
            };
            let mut registered = Registered {
                owner: header.sender().unwrap().to_string(),
                path: player,
                flags: HashMap::new(),
            };
            registered.update(properties);
            players.lock().unwrap().push(registered);
            Ok(())
        }
    }

    struct Device {
        adapter: OwnedObjectPath,
        connected: bool,
    }

    #[zbus::interface(name = "org.bluez.Device1")]
    impl Device {
        #[zbus(property)]
        fn address(&self) -> &str {
            ADDRESS
        }

        #[zbus(property)]
        fn adapter(&self) -> OwnedObjectPath {
            self.adapter.clone()
        }

        #[zbus(property)]
        fn connected(&self) -> bool {
            self.connected
        }
    }

    const NEXT: Keys = Keys {
        play_pause: false,
        next: true,
        previous: false,
    };

    #[tokio::test]
    async fn the_desktop_keeps_the_keys_that_no_gesture_needs() {
        let Some(bus) = PrivateBus::start("bluez") else {
            return;
        };
        let bluez = Bluez::start(&bus).await;
        let (keys, wanted) = watch::channel(NEXT);
        let (presses, mut pressed) = mpsc::unbounded_channel::<Press>();
        let script = async {
            // There's no flag for `Stop`, so that one comes along with any other.
            bluez.until_taken(&["Next", "Stop"]).await;
            bluez.press("Next").await;
            assert_eq!(pressed.recv().await.unwrap().key, Key::Next);

            keys.send_replace(Keys {
                play_pause: true,
                next: false,
                previous: true,
            });
            let others = ["Pause", "Play", "Previous", "Stop"];
            bluez.until_taken(&others).await;
            for (name, key) in
                others
                    .into_iter()
                    .zip([Key::Pause, Key::Play, Key::Previous, Key::Stop])
            {
                bluez.press(name).await;
                assert_eq!(pressed.recv().await.unwrap().key, key);
            }

            keys.send_replace(Keys::default());
            bluez.until_taken(&[]).await;
        };
        tokio::select! {
            reason = receive(bus.connect().await, ADDRESS, wanted, &presses) => panic!("{reason}"),
            () = script => {}
        }
    }

    #[tokio::test]
    async fn bluez_forgets_the_player_when_nobody_listens_any_more() {
        let Some(bus) = PrivateBus::start("bluez-gone") else {
            return;
        };
        let bluez = Bluez::start(&bus).await;
        let (_keys, wanted) = watch::channel(NEXT);
        let (presses, _pressed) = mpsc::unbounded_channel();
        tokio::select! {
            reason = receive(bus.connect().await, ADDRESS, wanted, &presses) => panic!("{reason}"),
            () = bluez.until_taken(&["Next", "Stop"]) => {}
        }
        bluez.until_gone().await;
    }

    #[tokio::test]
    async fn other_programs_cannot_press_keys() {
        let Some(bus) = PrivateBus::start("bluez-stranger") else {
            return;
        };
        let bluez = Bluez::start(&bus).await;
        let (_keys, wanted) = watch::channel(NEXT);
        let (presses, mut pressed) = mpsc::unbounded_channel::<Press>();
        let script = async {
            bluez.until_taken(&["Next", "Stop"]).await;
            let stranger = bus.connect().await;
            let player = bluez.player(&stranger).await;
            let _: () = player.call("Next", &()).await.unwrap();
            bluez.press("Stop").await;
            assert_eq!(pressed.recv().await.unwrap().key, Key::Stop);
        };
        tokio::select! {
            reason = receive(bus.connect().await, ADDRESS, wanted, &presses) => panic!("{reason}"),
            () = script => {}
        }
    }

    #[test]
    fn notices_the_program_that_may_get_the_keys_first() {
        let dir = TempDir::new("rival");
        let program = dir.0.join("mpris-proxy");
        std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        let mut proxy = Command::new(program)
            .args(["-c", "echo; read line"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // It only gets its name a moment after it was started.
        let mut output = proxy.stdout.take().unwrap();
        output.read_exact(&mut [0]).unwrap();
        let noticed = has_rival();
        proxy.kill().unwrap();
        proxy.wait().unwrap();
        assert!(noticed);
    }

    #[tokio::test]
    async fn says_why_there_are_no_keys() {
        let Some(bus) = PrivateBus::start("bluez-missing") else {
            return;
        };
        let reason = async |address: &str| {
            let (_keys, wanted) = watch::channel(NEXT);
            let (presses, _pressed) = mpsc::unbounded_channel();
            let receiving = receive(bus.connect().await, address, wanted, &presses);
            tokio::time::timeout(Duration::from_secs(5), receiving)
                .await
                .expect("it doesn't end")
        };
        let missing = reason(ADDRESS).await;
        assert!(missing.starts_with("BlueZ doesn't answer: "), "{missing}");

        let bluez = Bluez::start(&bus).await;
        assert_eq!(
            reason("00:11:22:33:44:55").await,
            "BlueZ doesn't know these headphones"
        );
        let server = bluez.connection.object_server();
        server.remove::<Media, _>("/org/bluez/hci1").await.unwrap();
        server.at("/org/bluez/hci1", Media(None)).await.unwrap();
        let refused = reason(ADDRESS).await;
        assert!(
            refused.starts_with("BlueZ doesn't hand over media keys: "),
            "{refused}"
        );
    }
}
