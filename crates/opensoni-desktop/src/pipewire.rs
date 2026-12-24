//! Which apps record from a microphone and which outputs something plays to,
//! from PipeWire's own `pw-dump --monitor`.

use std::collections::BTreeMap;
use std::io::{self, BufReader};
use std::process::{Child, Command, Stdio};

use serde_json::{Deserializer, Value};
use tokio::sync::{mpsc, watch};

/// What is going on with sound right now. `Option<Sound>` elsewhere means that
/// nobody may know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sound {
    /// The apps that record from a microphone.
    pub recording: Vec<String>,
    /// The Bluetooth addresses of the headphones that something plays to.
    pub playing: Vec<String>,
}

impl Sound {
    /// Whether something plays to the headphones with this address.
    pub fn plays_to(&self, address: &str) -> bool {
        self.playing
            .iter()
            .any(|playing| playing.eq_ignore_ascii_case(address))
    }
}

/// Reports what is going on until that stops working, and returns the reason.
pub async fn follow(sound: &watch::Sender<Option<Sound>>) -> String {
    let mut command = Command::new("pw-dump");
    command.arg("--monitor");
    follow_command(command, sound).await
}

async fn follow_command(mut command: Command, sound: &watch::Sender<Option<Sound>>) -> String {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut program = match command.spawn() {
        Ok(child) => Program(child),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return "pw-dump isn't installed. It comes with PipeWire's command-line tools".into();
        }
        Err(error) => return format!("pw-dump: {error}"),
    };
    let (updates, mut changes) = mpsc::unbounded_channel();
    let output = program.0.stdout.take();
    let reader = std::thread::Builder::new()
        .name("opensoni-pipewire".into())
        .spawn(move || {
            let Some(output) = output else { return };
            let mut graph = Graph::default();
            let documents =
                Deserializer::from_reader(BufReader::new(output)).into_iter::<Vec<Value>>();
            // Ends with the program.
            for objects in documents.map_while(Result::ok) {
                for object in &objects {
                    graph.update(object);
                }
                if updates.send(graph.sound()).is_err() {
                    return;
                }
            }
        });
    if let Err(error) = reader {
        return format!("pw-dump: {error}");
    }
    while let Some(latest) = changes.recv().await {
        sound.send_if_modified(|sound| sound.replace(latest.clone()).as_ref() != Some(&latest));
    }
    "PipeWire isn't running".into()
}

/// A program that ends when we lose interest in it.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The parts of PipeWire's graph that matter here, by object ID.
#[derive(Default)]
struct Graph(BTreeMap<u64, Object>);

enum Object {
    /// An app's stream that is recording.
    Recording(String),
    /// Bluetooth headphones, by address.
    Headphones(String),
    /// Sound on its way into the node with this ID.
    SoundInto(u64),
}

impl Graph {
    /// Takes one object in its new state, or its removal.
    fn update(&mut self, object: &Value) {
        let Some(id) = object["id"].as_u64() else {
            return;
        };
        // IDs get used again, so an object that doesn't matter replaces one that did.
        match Object::read(object) {
            Some(object) => self.0.insert(id, object),
            None => self.0.remove(&id),
        };
    }

    fn sound(&self) -> Sound {
        let mut sound = Sound::default();
        for object in self.0.values() {
            let (list, name) = match object {
                Object::Recording(app) => (&mut sound.recording, app),
                Object::SoundInto(node) => match self.0.get(node) {
                    Some(Object::Headphones(address)) => (&mut sound.playing, address),
                    _ => continue,
                },
                Object::Headphones(_) => continue,
            };
            if !list.contains(name) {
                list.push(name.clone());
            }
        }
        sound
    }
}

impl Object {
    fn read(object: &Value) -> Option<Self> {
        let info = &object["info"];
        let state = info["state"].as_str()?;
        match object["type"].as_str()? {
            "PipeWire:Interface:Link" if state == "active" => {
                info["input-node-id"].as_u64().map(Self::SoundInto)
            }
            "PipeWire:Interface:Node" => {
                let property = |name: &str| info["props"][name].as_str();
                let set = |name: &str| {
                    let value = &info["props"][name];
                    value == true || value == "true"
                };
                match property("media.class")? {
                    "Audio/Sink" => {
                        property("api.bluez5.address").map(|a| Self::Headphones(a.to_owned()))
                    }
                    "Stream/Input/Audio" => {
                        // Level meters, recordings of what the speakers play, and
                        // the inner ends of filters such as echo cancelling.
                        let aside = set("stream.monitor")
                            || set("stream.capture.sink")
                            || property("node.link-group").is_some();
                        let app = ["application.name", "node.description", "node.name"]
                            .into_iter()
                            .find_map(property)
                            .unwrap_or("An app");
                        (state == "running" && !aside).then(|| Self::Recording(app.to_owned()))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// From `pw-dump --monitor` 1.0.5 on a private PipeWire with virtual devices.
    /// In turn: `pw-record` from the microphone, the same watching the headset's
    /// output, the same as a level meter, then `pw-play` to the headset. Only the
    /// properties used here are left.
    const MONITOR: &str = include_str!("../fixtures/pw-dump-monitor.jsonl");
    const HEADSET: &str = "AA:BB:CC:DD:EE:FF";

    /// What was going on after each update, without repeats.
    fn replay(text: &str) -> Vec<Sound> {
        let mut graph = Graph::default();
        let mut sounds = Vec::new();
        for line in text.lines() {
            for object in serde_json::from_str::<Vec<Value>>(line).unwrap() {
                graph.update(&object);
            }
            sounds.push(graph.sound());
        }
        sounds.dedup();
        sounds
    }

    #[test]
    fn tells_recording_from_watching_and_playing() {
        let quiet = Sound::default();
        let recording = Sound {
            recording: vec!["pw-record".into()],
            ..quiet.clone()
        };
        let playing = Sound {
            playing: vec![HEADSET.into()],
            ..quiet.clone()
        };
        assert_eq!(
            replay(MONITOR),
            [quiet.clone(), recording, quiet.clone(), playing, quiet]
        );
    }

    /// Synthetic. A noise filter records all the time, whether or not an app
    /// listens to it. The app has a stream of its own.
    #[test]
    fn a_filter_only_counts_through_the_app_that_uses_it() {
        let filter = r#"[{"id": 1, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "node.name": "capture.rnnoise", "node.link-group": "filter-chain-1-2"}}}]"#;
        let app = r#"[{"id": 2, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "application.name": "Firefox", "node.name": "Firefox input"}}}]"#;
        let sounds = replay(&format!("{filter}\n{app}"));
        assert_eq!(sounds.len(), 2, "{sounds:?}");
        assert_eq!(sounds[0], Sound::default());
        assert_eq!(sounds[1].recording, ["Firefox"]);
    }

    fn script(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    /// Prints a recording stream named after the process that prints it.
    const RECORD: &str = r#"echo '[{"id": 1, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "application.name": "pid '$$'"}}}]'"#;

    async fn wait_for(updates: &mut watch::Receiver<Option<Sound>>, recording: bool) -> Sound {
        let change = updates.wait_for(|sound| {
            sound
                .as_ref()
                .is_some_and(|sound| sound.recording.is_empty() != recording)
        });
        let sound = tokio::time::timeout(Duration::from_secs(5), change)
            .await
            .expect("no update")
            .unwrap()
            .clone();
        sound.unwrap()
    }

    #[tokio::test]
    async fn reports_changes_as_they_come() {
        let (sound, mut updates) = watch::channel(None);
        let program = script(&format!(
            r#"{RECORD}; sleep 0.3; echo '[{{"id": 1, "info": null}}]'; sleep 0.3"#
        ));
        let script = async {
            wait_for(&mut updates, true).await;
            wait_for(&mut updates, false).await;
        };
        let (reason, ()) = tokio::join!(follow_command(program, &sound), script);
        assert!(reason.contains("PipeWire"), "{reason}");
    }

    #[tokio::test]
    async fn stops_the_program_when_nobody_needs_it() {
        let (sound, mut updates) = watch::channel(None);
        let program = script(&format!("{RECORD}; exec sleep 60"));
        let recording = tokio::select! {
            reason = follow_command(program, &sound) => panic!("{reason}"),
            sound = wait_for(&mut updates, true) => sound.recording,
        };
        let process = recording[0].strip_prefix("pid ").unwrap();
        assert!(!std::path::Path::new("/proc").join(process).exists());
    }

    #[tokio::test]
    async fn says_what_to_install() {
        let (sound, _) = watch::channel(None);
        let reason = follow_command(Command::new("no-such-pw-dump"), &sound).await;
        assert!(reason.contains("pw-dump"), "{reason}");
        assert!(reason.contains("install"), "{reason}");
    }
}
