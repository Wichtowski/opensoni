//! MDR v2 discovery and read-only layouts from ProtocolV2T1.hpp and ProtocolV2T2.hpp.

use super::{
    BandInfo, Capabilities, LevelRange, NoiseCapability, ProtocolInfo, Request, Setting,
    SettingReport, SupportFunction, string,
};
use crate::DataType::{DataMdr as T1, DataMdrNo2 as T2};

pub(super) fn protocol(body: &[u8]) -> Option<ProtocolInfo> {
    let [a, b, c, d, t1 @ (0 | 1), t2 @ (0 | 1)] = *body else {
        return None;
    };
    Some(ProtocolInfo {
        revision: u32::from_be_bytes([a, b, c, d]),
        table1: t1 == 0,
        table2: t2 == 0,
    })
}

pub(super) fn support(body: &[u8]) -> Option<Vec<SupportFunction>> {
    let (&count, entries) = body.split_first()?;
    let (entries, rest) = entries.as_chunks::<2>();
    (rest.is_empty() && entries.len() == count as usize).then(|| {
        entries
            .iter()
            .map(|&[id, priority]| SupportFunction {
                id,
                priority: Some(priority),
            })
            .collect()
    })
}

/// `MDRPodArray<AmbientSoundModeLevelSet>`: a count, then `mode, min, max, step` per entry.
pub(super) fn noise_capability(body: &[u8]) -> Option<NoiseCapability> {
    let (&count, entries) = body.split_first()?;
    let (entries, rest) = entries.as_chunks::<4>();
    if !rest.is_empty() || entries.len() != count as usize {
        return None;
    }
    let mut capability = NoiseCapability::default();
    for &[mode, min, max, step] in entries {
        if min > max {
            return None;
        }
        let range = Some(LevelRange { min, max, step });
        match mode {
            0x00 => capability.normal = range,
            0x01 => capability.voice = range,
            _ => {}
        }
    }
    Some(capability)
}

pub(super) fn battery_request(id: u8) -> Option<Request> {
    matches!(id, 0..=2 | 8..=10).then(|| Request::new(T1, [0x22, id], 0x23, Some(0x25)))
}

pub(super) fn settings(caps: &Capabilities) -> Vec<Setting> {
    use Setting::*;
    let mut result = Vec::new();
    let t1 = [
        (0x12, &[Codec][..]),
        (0x13, &[UpscalingEffect]),
        (
            0x50,
            &[
                EqualizerCapabilities,
                EqualizerBands,
                EqualizerAvailable,
                Equalizer,
            ],
        ),
        (0x69, &[NoiseButton]),
        (0xE2, &[Dsee]),
        (0xFC, &[SpeakToChat, SpeakToChatOptions]),
        (0xF1, &[AutoPause]),
        (0x25, &[AutoPowerOffOptions, AutoPowerOff]),
    ];
    for (id, settings) in t1 {
        if caps.has(T1, id) {
            result.extend(settings);
        }
    }
    if caps.has(T1, 0xE3) {
        result.push(ConnectionPriorityWithLdac);
    } else if caps.has(T1, 0xE1) {
        result.push(ConnectionPriority);
    }
    for slot in 0xD1..=0xD4 {
        if caps.has(T1, slot) {
            result.extend([GeneralCapability(slot), General(slot)]);
        }
    }
    for (id, setting) in [
        (0x41, VoiceGuidance),
        (0x31, SourceSwitch),
        (0x32, PairedDevices),
    ] {
        if caps.has(T2, id) {
            result.push(setting);
        }
    }
    result
}

pub(super) fn setting_request(setting: Setting) -> Option<Request> {
    use Setting::*;
    let (table, opcode, id, response, notify) = match setting {
        Codec => (T1, 0x12, 0x02, 0x13, Some(0x15)),
        UpscalingEffect => (T1, 0x12, 0x03, 0x13, Some(0x15)),
        EqualizerCapabilities => (T1, 0x50, 0x00, 0x51, None),
        EqualizerBands => (T1, 0x5A, 0x00, 0x5B, None),
        EqualizerAvailable => (T1, 0x52, 0x00, 0x53, Some(0x55)),
        Equalizer => (T1, 0x56, 0x00, 0x57, Some(0x59)),
        Dsee => (T1, 0xE6, 0x01, 0xE7, Some(0xE9)),
        ConnectionPriority => (T1, 0xE6, 0x00, 0xE7, Some(0xE9)),
        ConnectionPriorityWithLdac => (T1, 0xE6, 0x02, 0xE7, Some(0xE9)),
        SpeakToChat => (T1, 0xF6, 0x0C, 0xF7, Some(0xF9)),
        SpeakToChatOptions => (T1, 0xFA, 0x0C, 0xFB, Some(0xFD)),
        AutoPause => (T1, 0xF6, 0x01, 0xF7, Some(0xF9)),
        AutoPowerOffOptions => (T1, 0x20, 0x05, 0x21, None),
        AutoPowerOff => (T1, 0x26, 0x05, 0x27, Some(0x29)),
        NoiseButton => (T1, 0x66, 0x30, 0x67, Some(0x69)),
        GeneralCapability(slot @ 0xD1..=0xD4) => {
            return Some(Request::new(T1, [0xD0, slot, 0x01], 0xD1, None));
        }
        General(slot @ 0xD1..=0xD4) => (T1, 0xD6, slot, 0xD7, Some(0xD9)),
        General(_) | GeneralCapability(_) => return None,
        VoiceGuidance => (T2, 0x46, 0x01, 0x47, None),
        SourceSwitch => (T2, 0x36, 0x01, 0x37, Some(0x39)),
        PairedDevices => (T2, 0x36, 0x02, 0x37, Some(0x39)),
    };
    Some(Request::new(table, [opcode, id], response, notify))
}

pub(super) fn setting_report(setting: Setting, body: &[u8]) -> Option<SettingReport> {
    use Setting::*;
    Some(match (setting, body) {
        (EqualizerCapabilities, &[bands, steps, count, ref bytes @ ..]) => {
            let mut presets = Vec::new();
            let mut bytes = bytes;
            for _ in 0..count {
                let (&id, tail) = bytes.split_first()?;
                let (name, tail) = string(tail)?;
                presets.push((id, name));
                bytes = tail;
            }
            if !bytes.is_empty() {
                return None;
            }
            SettingReport::EqualizerCapabilities(super::EqualizerCapabilities {
                bands,
                steps,
                presets,
            })
        }
        (EqualizerBands, &[count, ref entries @ ..]) => {
            let (entries, rest) = entries.as_chunks::<3>();
            if !rest.is_empty() || entries.len() != count as usize {
                return None;
            }
            SettingReport::EqualizerBands(
                entries
                    .iter()
                    .map(|&[kind, high, low]| {
                        let value = u16::from_be_bytes([high, low]);
                        match kind {
                            0x01 => BandInfo::Hz(value),
                            0x02 => BandInfo::Khz(value),
                            0x10 => BandInfo::Specific(value),
                            _ => BandInfo::None,
                        }
                    })
                    .collect(),
            )
        }
        (EqualizerAvailable, &[status @ (0 | 1)]) => SettingReport::EqualizerAvailable(status == 0),
        (Equalizer, &[preset, count, ref steps @ ..]) if steps.len() == count as usize => {
            SettingReport::Equalizer {
                preset,
                steps: steps.to_vec(),
            }
        }
        (Dsee, &[value @ (0 | 1)]) => SettingReport::DseeAuto(value == 1),
        (UpscalingEffect, &[kind, status]) => SettingReport::UpscalingEffect { kind, status },
        (ConnectionPriority | ConnectionPriorityWithLdac, &[priority]) => {
            SettingReport::ConnectionPriority(match priority {
                0 => super::ConnectionPriority::SoundQuality,
                1 => super::ConnectionPriority::ConnectionStability,
                2 => super::ConnectionPriority::LowLatency,
                _ => return None,
            })
        }
        (SpeakToChat, &[enabled @ (0 | 1), preview @ (0 | 1)]) => SettingReport::SpeakToChat {
            enabled: enabled == 0,
            preview: preview == 0,
        },
        (SpeakToChatOptions, &[sensitivity, timeout]) => SettingReport::SpeakToChatOptions {
            sensitivity,
            timeout,
        },
        (AutoPause, &[enabled @ (0 | 1)]) => SettingReport::AutoPause(enabled == 0),
        (AutoPowerOffOptions, &[count, ref options @ ..]) if options.len() == count as usize => {
            SettingReport::AutoPowerOffOptions(options.to_vec())
        }
        (AutoPowerOff, &[current, last_timer]) => SettingReport::AutoPowerOff {
            current,
            last_timer,
        },
        (NoiseButton, &[value]) => SettingReport::NoiseButton(value),
        (GeneralCapability(slot), &[0, _, ref strings @ ..]) => {
            let (name, tail) = string(strings)?;
            let (_, rest) = string(tail)?;
            if !rest.is_empty() {
                return None;
            }
            SettingReport::GeneralCapability { slot, name }
        }
        (General(slot), &[0, enabled @ (0 | 1)]) => SettingReport::General {
            slot,
            enabled: enabled == 0,
        },
        (VoiceGuidance, &[enabled @ (0 | 1)]) => SettingReport::VoiceGuidance {
            enabled: enabled == 0,
            language: None,
        },
        (VoiceGuidance, &[enabled @ (0 | 1), language]) => SettingReport::VoiceGuidance {
            enabled: enabled == 0,
            language: Some(language),
        },
        (SourceSwitch, &[value]) => SettingReport::SourceSwitch(value),
        (PairedDevices, &[count, ref records @ ..]) => {
            let mut records = records;
            let mut connected = 0;
            for _ in 0..count {
                // Address, connection status, Class of Device, and friendly name.
                let (prefix, tail) = records.split_at_checked(21)?;
                connected += u8::from(prefix[17] != 0);
                let (_, tail) = string(tail)?;
                records = tail;
            }
            if records.len() != 1 {
                return None;
            }
            SettingReport::PairedDevices {
                paired: count,
                connected,
            }
        }
        _ => return None,
    })
}
