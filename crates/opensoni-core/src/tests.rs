use std::time::Duration;

use opensoni_proto::command::{CommandError, NoiseMode, v1};
use opensoni_proto::profile::{
    ChargingStatus, Codec, LevelRange, NoiseCapability, Query, Setting, SettingReport,
};
use opensoni_proto::{DataType, ProtocolVersion};
use opensoni_transport::fake::{self, FakeOptions, XM5_FIXTURE};

use crate::{CoreError, Device};

#[tokio::test]
async fn v1_ack_only_demo_still_sends_documented_anc_bytes() {
    let (host, fake) = fake::spawn(FakeOptions::default());
    let device = Device::new(host, ProtocolVersion::V1);
    device
        .set_noise_mode(NoiseMode::NoiseCancelling)
        .await
        .unwrap();
    let received = fake.received();
    assert_eq!(received.len(), 1);
    assert_eq!(
        received[0].payload,
        v1::set_noise_mode(NoiseMode::NoiseCancelling).unwrap()
    );
    assert_eq!(
        device.state().borrow().noise_mode,
        Some(NoiseMode::NoiseCancelling)
    );
}

#[tokio::test(start_paused = true)]
async fn initializes_xm5_from_reply_before_ack_and_reads_each_captured_setting() {
    let (host, fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    let status = device.initialize().await.unwrap();
    assert_eq!(status.model.as_deref(), Some("WH-1000XM5"));
    assert_eq!(status.firmware.as_deref(), Some("2.5.1"));
    assert_eq!(status.protocol.unwrap().revision, 0x03002016);
    assert_eq!(status.capabilities.table1.len(), 33);
    assert_eq!(status.capabilities.table2.len(), 6);
    assert_eq!(status.batteries.headset.unwrap().percent, Some(42));
    assert_eq!(
        status.batteries.headset.unwrap().charging,
        ChargingStatus::NotCharging
    );
    assert_eq!(
        status.settings.get(&Setting::Codec),
        Some(&SettingReport::Codec(Codec::Ldac))
    );
    assert!(
        matches!(status.settings.get(&Setting::EqualizerCapabilities),
        Some(SettingReport::EqualizerCapabilities(eq)) if eq.bands == 6 && eq.steps == 21 && eq.presets.len() == 12)
    );
    assert_eq!(
        status.settings.len(),
        status.capabilities.settings(ProtocolVersion::V2).len()
    );
    assert_eq!(status.settings.len(), 21);
    let ambient = LevelRange {
        min: 1,
        max: 20,
        step: 1,
    };
    assert_eq!(
        status.noise_capability,
        Some(NoiseCapability {
            normal: Some(ambient),
            voice: Some(ambient),
        })
    );
    assert!(status.unavailable.is_empty(), "{:?}", status.unavailable);
    // Protocol, model, firmware, two support tables, noise capability, noise, battery.
    assert_eq!(fake.received().len(), status.settings.len() + 8);
}

#[tokio::test(start_paused = true)]
async fn changes_noise_without_overwriting_stored_ambient_settings() {
    let (host, fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    device
        .set_noise_mode(NoiseMode::NoiseCancelling)
        .await
        .unwrap();
    let status = device.noise_status().await.unwrap();
    assert_eq!(status.mode, NoiseMode::NoiseCancelling);
    assert_eq!((status.ambient_level, status.voice_focus), (20, true));
    assert_eq!(
        fake.received().last().unwrap().payload,
        [0x68, 0x17, 1, 1, 0, 1, 20]
    );

    let ambient = NoiseMode::Ambient {
        level: 11,
        voice_focus: false,
    };
    device.set_noise_mode(ambient).await.unwrap();
    assert_eq!(device.noise_status().await.unwrap().mode, ambient);
}

/// The headphones keep an ambient level while cancelling noise. A profile that
/// used another level must not leave it behind.
#[tokio::test(start_paused = true)]
async fn restores_the_stored_ambient_level_with_the_mode() {
    let (host, fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    device
        .set_noise_mode(NoiseMode::NoiseCancelling)
        .await
        .unwrap();
    let original = device.noise_status().await.unwrap();
    assert_eq!((original.ambient_level, original.voice_focus), (20, true));
    device
        .set_noise_mode(NoiseMode::Ambient {
            level: 5,
            voice_focus: false,
        })
        .await
        .unwrap();

    let sent = fake.received().len();
    device.restore_noise(original).await.unwrap();
    assert_eq!(device.noise_status().await.unwrap(), original);
    // Mode and level go out together, so Ambient sound isn't heard in between.
    assert_eq!(fake.received().len(), sent + 1);
}

#[tokio::test(start_paused = true)]
async fn rejects_ambient_levels_outside_the_reported_range_without_sending() {
    let (host, fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    device.initialize().await.unwrap();
    let sent = fake.received().len();
    let result = device
        .set_noise_mode(NoiseMode::Ambient {
            level: 0,
            voice_focus: false,
        })
        .await;
    assert!(matches!(
        result,
        Err(CoreError::Command(CommandError::AmbientLevelOutOfRange(0)))
    ));
    assert_eq!(fake.received().len(), sent);
}

#[tokio::test(start_paused = true)]
async fn applies_unsolicited_battery_and_noise_and_clears_state_on_disconnect() {
    let (host, fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    device.initialize().await.unwrap();
    let mut updates = device.state();
    let commands = fake.received().len();

    fake.notify(DataType::DataMdrNo2, [0x25, 0, 99, 1]);
    fake.notify(DataType::DataMdr, [0x25, 0, 43, 1]);
    let update = tokio::time::timeout(
        Duration::from_secs(1),
        updates.wait_for(|state| state.battery_percent == Some(43)),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        update.batteries.headset.unwrap().charging,
        ChargingStatus::Charging
    );
    drop(update);

    fake.notify(DataType::DataMdr, [0x69, 0x17, 1, 0, 0, 1, 20]);
    let changed = tokio::time::timeout(
        Duration::from_secs(1),
        updates.wait_for(|state| state.noise_mode == Some(NoiseMode::Off)),
    )
    .await;
    assert!(changed.unwrap().is_ok());
    assert_eq!(fake.received().len(), commands);

    fake.disconnect();
    let disconnected = tokio::time::timeout(
        Duration::from_secs(1),
        updates.wait_for(|state| !state.connected),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(*disconnected, crate::DeviceState::default());
    drop(disconnected);
    assert!(matches!(
        device.initialize().await,
        Err(CoreError::Disconnected)
    ));
}

#[tokio::test(start_paused = true)]
async fn skips_missing_read_replies_and_blocks_noise_writes_without_its_capability() {
    let fixture = XM5_FIXTURE
        .lines()
        .filter(|line| !line.starts_with("0c 2200 "))
        .collect::<Vec<_>>()
        .join("\n");
    let (host, fake) = fake::spawn_emulator(&fixture).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    let state = device.initialize().await.unwrap();
    assert_eq!(state.unavailable, [Query::Battery(0)]);
    assert!(state.batteries.headset.is_none());
    assert!(state.noise.is_some());
    let sent = fake.received().len();
    device.initialize().await.unwrap();
    assert_eq!(fake.received().len(), sent);

    let (host, fake) = fake::spawn_emulator("0c 0000 0100030020160001\n0c 0600 070000").unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    assert!(matches!(
        device.set_noise_mode(NoiseMode::Off).await,
        Err(CoreError::Unsupported(Query::Noise))
    ));
    assert!(
        fake.received()
            .iter()
            .all(|frame| !matches!(frame.payload.first(), Some(0x66 | 0x68)))
    );
}

#[tokio::test(start_paused = true)]
async fn exposes_each_earbud_and_case_with_threshold_readbacks() {
    // Reply payloads from the reference WF-1000XM5 6.1.0 capture in IMPLEMENTATION_PLAN.md.
    // The reduced support list keeps only the two battery functions from that capture.
    let fixture = "0c 0000 0100030020160001\n0c 0600 07000229ff2aff\n0c 2209 2309000064006464\n0c 220a 230a35001e";
    let (host, _fake) = fake::spawn_emulator(fixture).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    let battery = device.battery_status().await.unwrap();
    assert!(battery.headset.is_none());
    assert_eq!(battery.left.unwrap().percent, Some(0));
    assert_eq!(battery.right.unwrap().percent, Some(100));
    assert_eq!(battery.case.unwrap().percent, Some(53));
    assert_eq!(battery.case.unwrap().threshold, Some(30));
}

#[tokio::test(start_paused = true)]
async fn initializes_v1_xm3_and_applies_noise_notifications() {
    // Reply payloads from mos9527/SonyHeadphonesClient tests/WH-1000XM3-4.5.2:
    // packets 000001 (protocol), 000009/000013 (model, firmware), 000023 (support list),
    // 000155 (noise), 000211 (battery) and 000306 (noise notification).
    let fixture = "\
0c 0000 01004010
0c 0401 05010a57482d31303030584d33
0c 0402 050205342e352e32
0c 0600 07001311c112131430716281424151a1e1e2d1d2f439
0c 6602 6702010202010000
0c 1000 11006400";
    let (host, fake) = fake::spawn_emulator(fixture).unwrap();
    let device = Device::new(host, ProtocolVersion::V1);
    let state = device.initialize().await.unwrap();
    assert_eq!(state.model.as_deref(), Some("WH-1000XM3"));
    assert_eq!(state.firmware.as_deref(), Some("4.5.2"));
    assert_eq!(state.protocol.unwrap().revision, 0x4010);
    assert_eq!(state.noise_mode, Some(NoiseMode::NoiseCancelling));
    assert_eq!(state.noise_capability, None);
    let battery = state.batteries.headset.unwrap();
    assert_eq!(battery.percent, Some(100));
    assert_eq!(battery.charging, ChargingStatus::NotCharging);
    // The XM3 advertises the codec indicator, but the fixture has no codec reply.
    assert_eq!(state.unavailable, [Query::Setting(Setting::Codec)]);

    let mut updates = device.state();
    fake.notify(
        DataType::DataMdr,
        [0x69, 0x02, 0x00, 0x02, 0x02, 0x01, 0x00, 0x00],
    );
    let off = tokio::time::timeout(
        Duration::from_secs(1),
        updates.wait_for(|state| state.noise_mode == Some(NoiseMode::Off)),
    )
    .await;
    assert!(off.unwrap().is_ok());
}

mod sound {
    use opensoni_proto::profile::{BandInfo, ConnectionPriority};
    use opensoni_proto::sound::Alert;

    use super::*;
    use crate::Applied;

    async fn xm5() -> (Device<tokio::io::DuplexStream>, fake::EmulatorHandle) {
        let (host, fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
        let device = Device::new(host, ProtocolVersion::V2);
        device.initialize().await.unwrap();
        (device, fake)
    }

    #[tokio::test(start_paused = true)]
    async fn reads_the_xm5_equaliser_with_labelled_bands() {
        let (device, _fake) = xm5().await;
        let state = device.state().borrow().clone();
        let eq = state.equalizer().unwrap();
        assert!(eq.available);
        assert_eq!(eq.preset, 0xA2);
        assert!(eq.editable());
        assert_eq!(eq.clear_bass, Some(9));
        assert_eq!(
            eq.bands,
            [
                (Some(BandInfo::Hz(400)), 0),
                (Some(BandInfo::Hz(1000)), 0),
                (Some(BandInfo::Hz(2500)), 2),
                (Some(BandInfo::Hz(6300)), 4),
                (Some(BandInfo::Hz(16000)), 6),
            ]
        );
        assert_eq!(eq.presets.len(), 12);
        assert_eq!(eq.presets[8], (0x17, "Speech".into()));
        assert_eq!(state.dsee(), Some(true));
        assert_eq!(state.codec(), Some(Codec::Ldac));
        assert_eq!(
            state.connection_priority(),
            Some(ConnectionPriority::SoundQuality)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn writes_custom_bands_and_confirms_from_the_notification() {
        let (device, fake) = xm5().await;
        let applied = device
            .set_eq_bands(Some(-3), &[1, 2, 3, 4, 5])
            .await
            .unwrap();
        assert_eq!(applied, Applied::Confirmed);
        assert_eq!(
            fake.received().last().unwrap().payload,
            [0x58, 0x00, 0xA2, 6, 7, 11, 12, 13, 14, 15]
        );
        let eq = device.state().borrow().equalizer().unwrap();
        assert_eq!(eq.clear_bass, Some(-3));
        assert_eq!(
            eq.bands.iter().map(|b| b.1).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );

        let sent = fake.received().len();
        for (clear_bass, bands) in [
            (Some(11), vec![0; 5]),
            (None, vec![0; 5]),
            (Some(0), vec![0; 4]),
        ] {
            assert!(matches!(
                device.set_eq_bands(clear_bass, &bands).await,
                Err(CoreError::InvalidValue(_))
            ));
        }
        assert_eq!(fake.received().len(), sent);
    }

    #[tokio::test(start_paused = true)]
    async fn selects_presets_and_only_edits_custom_ones() {
        let (device, fake) = xm5().await;
        assert_eq!(
            device.set_eq_preset(0x16).await.unwrap(),
            Applied::Confirmed
        );
        assert_eq!(
            fake.received().last().unwrap().payload,
            [0x58, 0x00, 0x16, 0x00]
        );
        assert_eq!(device.state().borrow().equalizer().unwrap().preset, 0x16);

        let sent = fake.received().len();
        assert!(matches!(
            device.set_eq_bands(Some(0), &[0; 5]).await,
            Err(CoreError::InvalidValue(_))
        ));
        assert!(matches!(
            device.set_eq_preset(0x01).await,
            Err(CoreError::InvalidValue(_))
        ));
        assert_eq!(fake.received().len(), sent);
    }

    #[tokio::test(start_paused = true)]
    async fn sets_dsee_and_connection_priority() {
        let (device, fake) = xm5().await;
        device.set_dsee(false).await.unwrap();
        assert_eq!(fake.received().last().unwrap().payload, [0xE8, 0x01, 0x00]);
        assert_eq!(device.state().borrow().dsee(), Some(false));

        device
            .set_connection_priority(ConnectionPriority::ConnectionStability)
            .await
            .unwrap();
        assert_eq!(fake.received().last().unwrap().payload, [0xE8, 0x00, 0x01]);
        assert_eq!(
            device.state().borrow().connection_priority(),
            Some(ConnectionPriority::ConnectionStability)
        );
        assert!(matches!(
            device
                .set_connection_priority(ConnectionPriority::LowLatency)
                .await,
            Err(CoreError::InvalidValue(_))
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn surfaces_an_alert_and_sends_the_answer() {
        // Without the priority reply the emulator can't confirm the write, so the alert decides it.
        let fixture = XM5_FIXTURE
            .lines()
            .filter(|line| !line.starts_with("0c e600 "))
            .collect::<Vec<_>>()
            .join("\n");
        let (host, fake) = fake::spawn_emulator(&fixture).unwrap();
        let device = Device::new(host, ProtocolVersion::V2);
        device.initialize().await.unwrap();
        let (applied, ()) = tokio::join!(
            device.set_connection_priority(ConnectionPriority::ConnectionStability),
            async {
                for _ in 0..20 {
                    tokio::task::yield_now().await;
                }
                fake.notify(DataType::DataMdr, [0x99, 0x00, 0x1C, 0x01]);
            }
        );
        let alert = Alert {
            message: 0x1C,
            action: 0x01,
        };
        assert_eq!(applied.unwrap(), Applied::NeedsAnswer(alert));
        assert_eq!(device.state().borrow().alert, Some(alert));
        device.respond_alert(true).await.unwrap();
        assert_eq!(
            fake.received().last().unwrap().payload,
            [0x98, 0x00, 0x1C, 0x01]
        );
        assert_eq!(device.state().borrow().alert, None);
        assert!(matches!(
            device.respond_alert(true).await,
            Err(CoreError::NoAlert)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn refuses_sound_writes_the_device_does_not_advertise() {
        let (host, fake) =
            fake::spawn_emulator("0c 0000 0100030020160001\n0c 0600 070000").unwrap();
        let device = Device::new(host, ProtocolVersion::V2);
        assert!(matches!(
            device.set_dsee(true).await,
            Err(CoreError::Unsupported(_))
        ));
        assert!(fake.received().iter().all(|frame| frame.payload[0] != 0xE8));
    }
}

mod events {
    use opensoni_proto::events::Log;

    use super::*;

    async fn emulate(fixture: &str) -> (Device<tokio::io::DuplexStream>, fake::EmulatorHandle) {
        let (host, fake) = fake::spawn_emulator(fixture).unwrap();
        let device = Device::new(host, ProtocolVersion::V2);
        device.initialize().await.unwrap();
        (device, fake)
    }

    /// A log entry with an empty value and no details, as the WH-1000XM6 sends them.
    fn log_entry(key: &str) -> Vec<u8> {
        let mut payload = vec![0xC9, 0x01, u8::try_from(key.len()).unwrap()];
        payload.extend(key.as_bytes());
        payload.extend([0x00, 0x00]);
        payload
    }

    /// On table 1 the same opcode reads the equaliser's band labels.
    fn pressure_reads(fake: &fake::EmulatorHandle) -> usize {
        fake.received()
            .iter()
            .filter(|frame| frame.data_type == DataType::DataMdrNo2 && frame.payload[0] == 0x5A)
            .count()
    }

    #[tokio::test(start_paused = true)]
    async fn follows_the_headphones_coming_off_and_going_back_on() {
        let (device, fake) = emulate(XM5_FIXTURE).await;
        assert_eq!(device.state().borrow().worn, None);
        device.watch_log(Log::Operation, true).await.unwrap();
        let request = fake.received().last().unwrap().clone();
        assert_eq!(request.data_type, DataType::DataMdr);
        assert_eq!(request.payload, [0xC4, 0x01, 0x00]);

        let mut updates = device.state();
        for (key, worn) in [("unitRemove", false), ("unitWear", true)] {
            fake.notify(DataType::DataMdr, log_entry(key));
            tokio::time::timeout(
                Duration::from_secs(1),
                updates.wait_for(|state| state.worn == Some(worn)),
            )
            .await
            .unwrap()
            .unwrap();
        }
        // Entries about anything else leave it as it was. The battery marks the end.
        fake.notify(DataType::DataMdr, log_entry("playPause"));
        fake.notify(DataType::DataMdr, [0x25, 0, 12, 0]);
        let after = tokio::time::timeout(
            Duration::from_secs(1),
            updates.wait_for(|state| state.battery_percent == Some(12)),
        )
        .await
        .unwrap()
        .unwrap()
        .clone();
        assert_eq!(after.worn, Some(true));
    }

    #[tokio::test(start_paused = true)]
    async fn asks_only_headphones_that_advertise_the_feature() {
        let (device, fake) =
            emulate("0c 0000 0100030020160000\n0c 0600 070000\n0e 0600 070000").await;
        let sent = fake.received().len();
        for log in [Log::Action, Log::Operation] {
            assert!(matches!(
                device.watch_log(log, true).await,
                Err(CoreError::NotOffered(_))
            ));
        }
        assert!(matches!(
            device.read_sound_pressure().await,
            Err(CoreError::NotOffered(_))
        ));
        assert_eq!(fake.received().len(), sent);
    }

    #[tokio::test(start_paused = true)]
    async fn each_log_has_its_own_function() {
        // Made-up headphones that keep only one of the logs: C1 is the action log, C2 the
        // operation log.
        for (function, kept, other, switch) in [
            ("c1", Log::Action, Log::Operation, [0xC4, 0x00, 0x00]),
            ("c2", Log::Operation, Log::Action, [0xC4, 0x01, 0x00]),
        ] {
            let fixture = format!("0c 0000 0100030020160001\n0c 0600 070001{function}ff");
            let (device, fake) = emulate(&fixture).await;
            device.watch_log(kept, true).await.unwrap();
            assert_eq!(fake.received().last().unwrap().payload, switch);
            let sent = fake.received().len();
            let refused = device.watch_log(other, true).await.unwrap_err();
            let name = match other {
                Log::Action => "these headphones don't offer an action log",
                Log::Operation => "these headphones don't offer an operation log",
            };
            assert_eq!(refused.to_string(), name);
            assert_eq!(fake.received().len(), sent);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn reports_speak_to_chat_hearing_you() {
        let (device, fake) = emulate(XM5_FIXTURE).await;
        let mut updates = device.state();
        assert_eq!(updates.borrow().speak_to_chat_active, None);
        for active in [true, false] {
            fake.notify(DataType::DataMdr, [0xF5, 0x0C, 0x00, u8::from(active)]);
            tokio::time::timeout(
                Duration::from_secs(1),
                updates.wait_for(|state| state.speak_to_chat_active == Some(active)),
            )
            .await
            .unwrap()
            .unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn reads_the_sound_pressure_when_asked() {
        // Synthetic reply: the XM5 advertises function 50, but its answer isn't captured yet.
        let fixture = format!("{XM5_FIXTURE}\n0e 5a00 5b0048ff");
        let (device, fake) = emulate(&fixture).await;
        assert_eq!(pressure_reads(&fake), 0, "connecting must not read it");
        assert_eq!(device.read_sound_pressure().await.unwrap(), Some(72));
        assert_eq!(device.state().borrow().sound_pressure, Some(72));
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_sound_pressure_read_is_not_repeated() {
        let (device, fake) = emulate(XM5_FIXTURE).await;
        for _ in 0..2 {
            assert!(matches!(
                device.read_sound_pressure().await,
                Err(CoreError::NoResponse(Query::SoundPressure(0)))
            ));
        }
        assert_eq!(pressure_reads(&fake), 1);
        // The rest of the connection still works.
        device.set_noise_mode(NoiseMode::Off).await.unwrap();
    }
}

mod behaviour {
    use opensoni_proto::behaviour::{NoiseButton, StcSensitivity, StcTimeout};

    use super::*;
    use crate::{Applied, AutoPowerOffState, GeneralSetting, SpeakToChatState};

    async fn xm5() -> (Device<tokio::io::DuplexStream>, fake::EmulatorHandle) {
        let (host, fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
        let device = Device::new(host, ProtocolVersion::V2);
        device.initialize().await.unwrap();
        (device, fake)
    }

    #[tokio::test(start_paused = true)]
    async fn reads_the_xm5_behaviour_settings() {
        let (device, _fake) = xm5().await;
        let state = device.state().borrow().clone();
        assert_eq!(
            state.speak_to_chat(),
            Some(SpeakToChatState {
                enabled: false,
                sensitivity: Some(StcSensitivity::Auto),
                timeout: Some(StcTimeout::Standard),
            })
        );
        assert_eq!(state.auto_pause(), Some(false));
        assert_eq!(
            state.auto_power_off(),
            Some(AutoPowerOffState {
                current: 0x10,
                last_timer: 0x00,
                options: vec![0x10, 0x11],
            })
        );
        assert_eq!(state.noise_button(), Some(Some(NoiseButton::CancelAmbient)));
        assert_eq!(
            state.general_settings(),
            [
                GeneralSetting {
                    slot: 0xD1,
                    name: "TOUCH_PANEL_SETTING".into(),
                    enabled: true,
                },
                GeneralSetting {
                    slot: 0xD2,
                    name: "MULTIPOINT_SETTING".into(),
                    enabled: true,
                },
            ]
        );
        assert_eq!(state.voice_guidance(), Some(true));
        assert_eq!(state.paired_devices(), Some((0, 0)));
    }

    #[tokio::test(start_paused = true)]
    async fn writes_speak_to_chat_and_its_options() {
        let (device, fake) = xm5().await;
        assert_eq!(
            device.set_speak_to_chat(true).await.unwrap(),
            Applied::Confirmed
        );
        assert_eq!(
            fake.received().last().unwrap().payload,
            [0xF8, 0x0C, 0x00, 0x01]
        );
        assert_eq!(
            device
                .set_speak_to_chat_options(StcSensitivity::High, StcTimeout::Never)
                .await
                .unwrap(),
            Applied::Confirmed
        );
        assert_eq!(
            fake.received().last().unwrap().payload,
            [0xFC, 0x0C, 0x01, 0x03]
        );
        let stc = device.state().borrow().speak_to_chat().unwrap();
        assert_eq!(
            stc,
            SpeakToChatState {
                enabled: true,
                sensitivity: Some(StcSensitivity::High),
                timeout: Some(StcTimeout::Never),
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn writes_auto_pause_auto_off_and_the_noise_button() {
        let (device, fake) = xm5().await;
        device.set_auto_pause(true).await.unwrap();
        assert_eq!(fake.received().last().unwrap().payload, [0xF8, 0x01, 0x00]);
        assert_eq!(device.state().borrow().auto_pause(), Some(true));

        device.set_auto_power_off(0x11).await.unwrap();
        // The last timer the headphones reported (00) goes back unchanged.
        assert_eq!(
            fake.received().last().unwrap().payload,
            [0x28, 0x05, 0x11, 0x00]
        );
        assert_eq!(
            device.state().borrow().auto_power_off().unwrap().current,
            0x11
        );

        device
            .set_noise_button(NoiseButton::AmbientOff)
            .await
            .unwrap();
        assert_eq!(fake.received().last().unwrap().payload, [0x68, 0x30, 0x04]);
        assert_eq!(
            device.state().borrow().noise_button(),
            Some(Some(NoiseButton::AmbientOff))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn refuses_options_the_headphones_do_not_offer() {
        let (device, fake) = xm5().await;
        let sent = fake.received().len();
        assert!(matches!(
            device.set_auto_power_off(0x00).await,
            Err(CoreError::InvalidValue(_))
        ));
        assert!(matches!(
            device.set_general(0xD3, true).await,
            Err(CoreError::Unsupported(_))
        ));
        assert_eq!(fake.received().len(), sent);
    }

    #[tokio::test(start_paused = true)]
    async fn turns_general_settings_off_and_on() {
        let (device, fake) = xm5().await;
        device.set_general(0xD1, false).await.unwrap();
        assert_eq!(
            fake.received().last().unwrap().payload,
            [0xD8, 0xD1, 0x00, 0x01]
        );
        let state = device.state().borrow().clone();
        assert!(
            !state
                .general_setting("TOUCH_PANEL_SETTING")
                .unwrap()
                .enabled
        );
        assert!(state.general_setting("MULTIPOINT_SETTING").unwrap().enabled);
    }

    #[tokio::test(start_paused = true)]
    async fn writes_voice_guidance_on_table_two_and_reads_it_back() {
        let (device, fake) = xm5().await;
        assert_eq!(
            device.set_voice_guidance(false).await.unwrap(),
            Applied::Confirmed
        );
        let received = fake.received();
        let write = received
            .iter()
            .rev()
            .find(|frame| frame.payload.first() == Some(&0x48))
            .unwrap();
        assert_eq!(write.data_type, DataType::DataMdrNo2);
        assert_eq!(write.payload, [0x48, 0x01, 0x01]);
        // No notification exists for this setting, so the core reads it back.
        assert_eq!(received.last().unwrap().payload, [0x46, 0x01]);
        assert_eq!(device.state().borrow().voice_guidance(), Some(false));
    }

    #[tokio::test(start_paused = true)]
    async fn follows_changes_made_on_the_headphones() {
        let (device, fake) = xm5().await;
        let mut updates = device.state();
        // Speak-to-Chat switched on from the headset (SystemNtfyParamSmartTalking).
        fake.notify(DataType::DataMdr, [0xF9, 0x0C, 0x00, 0x01]);
        let changed = tokio::time::timeout(
            Duration::from_secs(1),
            updates.wait_for(|state| state.speak_to_chat().is_some_and(|stc| stc.enabled)),
        )
        .await;
        assert!(changed.unwrap().is_ok());
        // Auto-pause shares the F9 notification but not its inquiry, so it stays as it was.
        assert_eq!(device.state().borrow().auto_pause(), Some(false));
    }
}
