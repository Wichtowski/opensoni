//! Desktop-side Bluetooth audio settings.
//!
//! The headphones' control protocol can report the codec in use, but none of
//! the sources we follow document a command that chooses one. The codec is
//! negotiated by the computer's Bluetooth audio stack, so OpenSoni switches it
//! there: PipeWire (through its PulseAudio interface) exposes one card profile
//! per A2DP codec, named `a2dp-sink-<codec>` with a description that ends in
//! `codec <NAME>)`. This crate lists those profiles and selects one with
//! `pactl`.
//!
//! Nothing here talks to the headphones, so it cannot change their settings.

use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

/// One A2DP playback profile of a Bluetooth card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodecProfile {
    /// The card profile name, such as `a2dp-sink-aac`.
    pub profile: String,
    /// The codec name from the profile description, such as `AAC`.
    pub codec: String,
}

/// The A2DP profiles a connected Bluetooth card offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodecChoices {
    pub card: String,
    /// The active profile, which may be a headset (HFP) or `off` profile.
    pub active: String,
    /// Available A2DP playback profiles, roughly from lowest to highest quality.
    pub profiles: Vec<CodecProfile>,
}

impl CodecChoices {
    /// The A2DP profile in use, if the card is playing through one.
    pub fn active_profile(&self) -> Option<&CodecProfile> {
        self.profiles.iter().find(|p| p.profile == self.active)
    }

    /// Finds a profile by codec name (`ldac`, `SBC-XQ`, `sbc_xq`) or profile name.
    pub fn find(&self, name: &str) -> Option<&CodecProfile> {
        let wanted = normalise(name);
        self.profiles.iter().find(|p| {
            normalise(&p.codec) == wanted || p.profile == name || normalise(&p.profile) == wanted
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("could not run pactl (is PipeWire or PulseAudio installed?): {0}")]
    Spawn(#[from] std::io::Error),
    #[error("pactl failed: {0}")]
    Pactl(String),
    #[error("could not read pactl output: {0}")]
    Parse(String),
    #[error("the audio server has no Bluetooth card for {0}")]
    NoCard(String),
    #[error("{0} is not an available codec here")]
    UnknownCodec(String),
}

/// The PipeWire/PulseAudio card name BlueZ devices get: `bluez_card.AA_BB_CC_DD_EE_FF`.
pub fn card_name(address: &str) -> String {
    format!(
        "bluez_card.{}",
        address.to_ascii_uppercase().replace(':', "_")
    )
}

/// Reads the codec profiles for the headphones at `address`.
pub fn codec_choices(address: &str) -> Result<CodecChoices, AudioError> {
    let output = pactl(&["--format=json", "list", "cards"])?;
    parse_cards(&output, &card_name(address))?.ok_or_else(|| AudioError::NoCard(address.into()))
}

/// How long [`set_codec`] waits for the audio server to finish switching.
const SWITCH_TIMEOUT: Duration = Duration::from_secs(5);
const SWITCH_POLL: Duration = Duration::from_millis(250);

/// Switches the headphones at `address` to the profile for `codec`.
///
/// The audio server renegotiates the stream after `pactl` returns, which takes
/// a second or two, so this blocks until the card reports the new profile (or
/// [`SWITCH_TIMEOUT`] passes) and returns the choices as they are then.
pub fn set_codec(address: &str, codec: &str) -> Result<CodecChoices, AudioError> {
    let choices = codec_choices(address)?;
    let profile = choices
        .find(codec)
        .cloned()
        .ok_or_else(|| AudioError::UnknownCodec(codec.into()))?;
    pactl(&["set-card-profile", &choices.card, &profile.profile])?;
    let deadline = Instant::now() + SWITCH_TIMEOUT;
    loop {
        let choices = codec_choices(address)?;
        if choices.active == profile.profile || Instant::now() >= deadline {
            return Ok(choices);
        }
        std::thread::sleep(SWITCH_POLL);
    }
}

fn pactl(args: &[&str]) -> Result<String, AudioError> {
    let output = Command::new("pactl")
        .args(args)
        .env("LC_ALL", "C")
        .output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AudioError::Pactl(stderr.trim().to_owned()));
    }
    String::from_utf8(output.stdout).map_err(|error| AudioError::Parse(error.to_string()))
}

/// Parses `pactl --format=json list cards` and returns the named card's A2DP profiles.
pub fn parse_cards(json: &str, card: &str) -> Result<Option<CodecChoices>, AudioError> {
    let cards: Value =
        serde_json::from_str(json).map_err(|error| AudioError::Parse(error.to_string()))?;
    let cards = cards
        .as_array()
        .ok_or_else(|| AudioError::Parse("expected a list of cards".into()))?;
    let Some(found) = cards
        .iter()
        .find(|c| c.get("name").and_then(Value::as_str) == Some(card))
    else {
        return Ok(None);
    };
    let active = found
        .get("active_profile")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut profiles: Vec<CodecProfile> = found
        .get("profiles")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(name, _)| name.starts_with("a2dp-sink"))
        .filter(|(_, info)| info.get("available").and_then(Value::as_bool) != Some(false))
        .filter_map(|(name, info)| {
            let description = info.get("description").and_then(Value::as_str)?;
            Some(CodecProfile {
                profile: name.clone(),
                codec: codec_from_description(description)?,
            })
        })
        .collect();
    profiles.sort_by_key(|p| (rank(&p.codec), p.codec.clone()));
    Ok(Some(CodecChoices {
        card: card.to_owned(),
        active,
        profiles,
    }))
}

/// `High Fidelity Playback (A2DP Sink, codec LDAC)` → `LDAC`.
fn codec_from_description(description: &str) -> Option<String> {
    let start = description.rfind("codec ")? + "codec ".len();
    let rest = &description[start..];
    let name = rest.split(')').next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Orders codecs from basic to high bitrate; unknown ones go last.
fn rank(codec: &str) -> u8 {
    match normalise(codec).as_str() {
        "sbc" => 0,
        "sbcxq" => 1,
        "aac" => 2,
        "aptx" => 3,
        "aptxll" => 4,
        "aptxhd" => 5,
        "lc3" | "lc3plushr" => 6,
        "ldac" => 7,
        _ => 8,
    }
}

fn normalise(name: &str) -> String {
    name.trim_start_matches("a2dp-sink")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured with `pactl --format=json list cards` (pactl 17.0, PipeWire) while a
    /// WH-1000XM5 was connected, trimmed to the Bluetooth card, with the address
    /// replaced by `AA:BB:CC:DD:EE:FF`.
    const XM5_CARDS: &str = include_str!("../fixtures/pactl-17-wh1000xm5-cards.json");

    fn xm5() -> CodecChoices {
        parse_cards(XM5_CARDS, &card_name("aa:bb:cc:dd:ee:ff"))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn names_the_bluez_card() {
        assert_eq!(
            card_name("aa:bb:cc:dd:ee:ff"),
            "bluez_card.AA_BB_CC_DD_EE_FF"
        );
    }

    #[test]
    fn lists_a2dp_codecs_in_quality_order() {
        let choices = xm5();
        let codecs: Vec<_> = choices.profiles.iter().map(|p| p.codec.as_str()).collect();
        assert_eq!(codecs, ["SBC", "SBC-XQ", "AAC", "LDAC"]);
        assert_eq!(choices.active_profile().unwrap().codec, "LDAC");
        assert_eq!(choices.find("ldac").unwrap().profile, "a2dp-sink");
    }

    #[test]
    fn finds_codecs_by_any_spelling() {
        let choices = xm5();
        for name in ["sbc-xq", "SBC_XQ", "sbcxq", "a2dp-sink-sbc_xq"] {
            assert_eq!(choices.find(name).unwrap().profile, "a2dp-sink-sbc_xq");
        }
        assert!(choices.find("aptx").is_none());
    }

    #[test]
    fn headset_profile_has_no_active_codec() {
        let json = XM5_CARDS.replace(
            "\"active_profile\": \"a2dp-sink\"",
            "\"active_profile\": \"headset-head-unit\"",
        );
        let choices = parse_cards(&json, "bluez_card.AA_BB_CC_DD_EE_FF")
            .unwrap()
            .unwrap();
        assert_eq!(choices.active, "headset-head-unit");
        assert!(choices.active_profile().is_none());
    }

    #[test]
    fn skips_unavailable_profiles_and_missing_cards() {
        let json = XM5_CARDS.replacen("\"available\": true", "\"available\": false", 2);
        let choices = parse_cards(&json, "bluez_card.AA_BB_CC_DD_EE_FF")
            .unwrap()
            .unwrap();
        // `off` and `a2dp-sink-sbc` are the first two profiles in the fixture.
        assert!(choices.find("sbc").is_none());
        assert!(
            parse_cards(XM5_CARDS, "bluez_card.00_00_00_00_00_00")
                .unwrap()
                .is_none()
        );
        assert!(parse_cards("{}", "x").is_err());
    }

    #[test]
    fn reads_the_codec_from_descriptions() {
        assert_eq!(
            codec_from_description("High Fidelity Playback (A2DP Sink, codec SBC-XQ)").as_deref(),
            Some("SBC-XQ")
        );
        assert_eq!(codec_from_description("Off"), None);
    }
}
