//! Human-readable output, from the same status the app and `status --json` use.

use opensoni_ipc::Status;
use opensoni_ipc::status::{
    Batteries, Charging, Connection, DeviceStatus, Equalizer, Mode, Noise, NoiseCycle, Priority,
    Sensitivity, Timeout,
};

pub fn on_off(enabled: bool) -> &'static str {
    if enabled { "on" } else { "off" }
}

/// One line for `opensoni status`.
pub fn summary(status: &Status) -> String {
    match (status.state, &status.device) {
        (Connection::Connected, Some(device)) => {
            let mut parts = vec![device.model.clone().unwrap_or_else(|| device.name.clone())];
            if let Some(percent) = device.battery {
                parts.push(format!("battery {percent}%"));
            }
            if let Some(noise) = device.noise {
                parts.push(noise_label(noise).into());
            }
            if let Some(eq) = &device.equalizer {
                parts.push(format!("EQ {}", eq.preset.name));
            }
            if let Some(codec) = &device.codec {
                parts.push(codec.clone());
            }
            parts.join(" · ")
        }
        (Connection::Connecting, Some(device)) => format!("{}: connecting", device.name),
        _ => format!(
            "No headphones{}",
            status
                .message
                .as_ref()
                .map_or(String::new(), |message| format!(": {message}"))
        ),
    }
}

pub fn noise_label(noise: Noise) -> &'static str {
    match noise.mode {
        Mode::Off => "Noise control off",
        Mode::NoiseCancelling => "Noise cancelling",
        Mode::Ambient => "Ambient sound",
    }
}

pub fn info(device: &DeviceStatus) {
    println!("{}", device.model.as_deref().unwrap_or(&device.name));
    if let Some(firmware) = &device.firmware {
        println!("Firmware {firmware}");
    }
    if let Some(revision) = &device.protocol.revision {
        println!("MDR {:?} revision {revision}", device.protocol.version);
    }
    for (name, functions) in [
        ("T1", &device.protocol.table1),
        ("T2", &device.protocol.table2),
    ] {
        if !functions.is_empty() {
            println!("{name} functions {}", functions.join(" "));
        }
    }
    batteries(&device.batteries);
    if let Some(state) = device.noise {
        noise(state);
        for (label, range) in [
            ("", state.ambient_range),
            (" with voice focus", state.ambient_range_voice),
        ] {
            if let Some(range) = range {
                println!(
                    "Ambient level range{label} {}–{} (step {})",
                    range.min, range.max, range.step
                );
            }
        }
    }
    if let Some(eq) = &device.equalizer {
        println!("EQ preset {}", eq.preset.name);
    }
    if let Some(dsee) = device.dsee {
        println!("DSEE {}", if dsee { "auto" } else { "off" });
    }
    if let Some(codec) = &device.codec {
        println!("Codec {codec}");
    }
    if let Some(priority) = device.connection_priority {
        println!("{}", priority_label(priority));
    }
    if let Some(stc) = device.speak_to_chat {
        println!("Speak-to-Chat {}", on_off(stc.enabled));
    }
    if let Some(enabled) = device.auto_pause {
        println!("Pause when taken off: {}", on_off(enabled));
    }
    if let Some(auto_off) = &device.auto_power_off {
        println!("Auto power off: {}", auto_off.current.label);
    }
    if let Some(cycle) = device.noise_button {
        println!("NC/AMB button: {}", cycle_label(cycle));
    }
    for setting in &device.general {
        println!("{}: {}", setting.label, on_off(setting.enabled));
    }
    if let Some(enabled) = device.voice_guidance {
        println!("Voice guidance: {}", on_off(enabled));
    }
    if let Some(paired) = device.paired_devices {
        println!(
            "Paired devices: {} ({} connected)",
            paired.paired, paired.connected
        );
    }
    if let Some(alert) = &device.alert {
        println!("Waiting for an answer: {alert}");
    }
    for query in &device.protocol.no_reply {
        println!("No reply for {query}");
    }
}

pub fn batteries(batteries: &Batteries) {
    let rows = [
        ("Headset", batteries.headset),
        ("Left", batteries.left),
        ("Right", batteries.right),
        ("Case", batteries.case),
    ];
    if rows.iter().all(|(_, battery)| battery.is_none()) {
        println!("No battery report available");
    }
    for (label, battery) in rows {
        if let Some(battery) = battery {
            let percent = battery
                .percent
                .map_or("unknown".into(), |percent| format!("{percent}%"));
            let charging = match battery.charging {
                Charging::NotCharging => "not charging",
                Charging::Charging => "charging",
                Charging::Charged => "charged",
                Charging::Unknown => "charging status unknown",
            };
            println!("{label} battery {percent} ({charging})");
        }
    }
}

pub fn noise(noise: Noise) {
    let mode = match noise.mode {
        Mode::Off => "Off",
        Mode::NoiseCancelling => "NoiseCancelling",
        Mode::Ambient => "Ambient",
    };
    println!("Noise mode {mode}");
    println!("Stored ambient level {}", noise.ambient_level);
    println!("Focus on voices {}", on_off(noise.voice_focus));
}

pub fn equalizer(eq: &Equalizer) {
    println!(
        "Preset {}{}",
        eq.preset.name,
        if eq.available {
            ""
        } else {
            " (unavailable right now)"
        }
    );
    let range = eq.max_level;
    if let Some(level) = eq.clear_bass {
        println!("  Clear Bass {level:+} (−{range}…+{range})");
    }
    for band in &eq.bands {
        println!("  {:>8} {:+} (−{range}…+{range})", band.label, band.level);
    }
    if !eq.editable {
        println!("  Bands are editable on Custom and User Setting presets.");
    }
    let names: Vec<&str> = eq
        .presets
        .iter()
        .map(|preset| preset.name.as_str())
        .collect();
    println!("Presets: {}", names.join(", "));
}

pub fn priority_label(priority: Priority) -> &'static str {
    match priority {
        Priority::SoundQuality => "Prefer sound quality",
        Priority::ConnectionStability => "Prefer stable connection",
        Priority::LowLatency => "Prefer low latency",
    }
}

pub fn cycle_label(cycle: NoiseCycle) -> &'static str {
    match cycle.button() {
        Some(button) => button.label(),
        None => "(a cycle OpenSoni doesn't know)",
    }
}

pub fn sensitivity_label(sensitivity: Sensitivity) -> &'static str {
    opensoni_proto::behaviour::StcSensitivity::from(sensitivity).label()
}

pub fn timeout_label(timeout: Timeout) -> &'static str {
    opensoni_proto::behaviour::StcTimeout::from(timeout).label()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarises_without_headphones() {
        assert_eq!(
            summary(&Status::searching("Bluetooth is off")),
            "No headphones: Bluetooth is off"
        );
    }
}
