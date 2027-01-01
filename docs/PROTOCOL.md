# Protocol notes

Everything here was learned from two MIT-licensed projects:

- [Plutoberth/SonyHeadphonesClient](https://github.com/Plutoberth/SonyHeadphonesClient) (archived July 2025): framing, ACKs, v1 noise-cancelling command.
- [mos9527/SonyHeadphonesClient](https://github.com/mos9527/SonyHeadphonesClient): service UUIDs for v1 and v2, generated command tables for both protocol versions (`libmdr/include/mdr/Generated`), per-model notes in `docs/device-support`.

OpenSoni reimplements these in Rust rather than copying code. Facts that were verified on our own hardware get a ✅.

## Transport

Bluetooth Classic RFCOMM (serial port profile). The device exposes one of two service UUIDs:

| Protocol | Service UUID | Example models |
| --- | --- | --- |
| v1 | `96CC203E-5068-46AD-B32D-E316F5E069BA` | WH-1000XM3 |
| v2 | `956C7B26-D49A-4BA8-B03F-B17D393CB6E2` | WH-1000XM5 and newer |

Check `docs/device-support` in mos9527's repo for the model you have.

## Framing

```
3E | type | seq | len (u32 big-endian) | payload | checksum | 3C
```

- `checksum` is the 8-bit wrapping sum of `type`, `seq`, `len` and `payload`.
- Everything between the markers is escaped: `3C`, `3D` and `3E` become `3D 2C`, `3D 2D` and `3D 2E`.
- `type`: `0` data, `1` ACK, `12` MDR (main command channel), `14` MDR no. 2. Others exist; the codec keeps unknown values as `DataType::Other`.

## Sequencing

Stop-and-wait. Send a frame with seq `s`, wait for an ACK frame with seq `1 - s`, then flip `s`. Frames from the device get the same treatment: answer seq `s` with an ACK carrying `1 - s`.

## Commands

### v1: noise cancelling / ambient sound

Sent as type `12`:

```
68 02 effect 01 dual_single 01 asm_id level
```

| Mode | effect | dual_single | asm_id | level |
| --- | --- | --- | --- | --- |
| Off | `00` | `00` | `00` | `FF` |
| Noise cancelling | `11` | `02` | `00` | `00` |
| Ambient, level n (2–19) | `11` | `00` | `00` (`01` = voice focus) | n |

### v2: WH-1000XM5 noise control

Send `00 00` to get protocol information, then `66 17` to request the current noise settings. The headset replies with `67 17` followed by five bytes. Mode changes use `68 17`, and the headset sends `69 17` when the new settings take effect.

| Field | Values |
| --- | --- |
| Change status | `01` for a completed change |
| Effect | `00` off, `01` on |
| Mode | `00` noise cancelling, `01` ambient sound |
| Focus on voices | `00` off, `01` on |
| Ambient level | within the range from `61 17` below |

See the [XM5 protocol notes from omarchy-headphones](https://github.com/ncr/omarchy-headphones/blob/main/PROTOCOL.md#wh-1000xm5).

`60 17` (`NcAsmGetCapability`) returns `61 17 count` followed by `count` entries of `ambient_mode min max step` (`AmbientSoundModeLevelSet` and `Range` in mos9527's `ProtocolV2T1.hpp` / `ProtocolV2.hpp`). Ambient mode `00` is normal and `01` is focus on voices. The WH-1000XM5 on firmware 2.5.1 reports `61 17 02 00 01 14 01 01 01 14 01`: both modes accept 1–20 in steps of 1. OpenSoni rejects levels outside the reported range before sending anything.

## Connection handshake (v2)

OpenSoni sends these GETs on connect, in order, and waits for each matching reply (same table, reply opcode and inquiry byte) for up to 2 seconds. Unanswered optional reads are recorded as unavailable and not retried on that connection.

| Step | Table | GET | Reply | Layout after the two header bytes | Source |
| --- | --- | --- | --- | --- | --- |
| Protocol info | 12 | `00 00` | `01 00` | 32-bit big-endian version, T1 flag, T2 flag (`00` = enabled) | `ConnectRetProtocolInfo` |
| Model name | 12 | `04 01` | `05 01` | length-prefixed string | `ConnectRetDeviceInfo` |
| Firmware | 12 | `04 02` | `05 02` | length-prefixed string | `ConnectRetDeviceInfo` |
| Support functions | 12, 14 | `06 00` | `07 00` | count, then `(function id, priority)` pairs | `ConnectRetSupportFunction` |
| Noise capability | 12 | `60 17` | `61 17` | see above | `NcAsmRetCapabilityModeNcDualModeSwitchAsmSeamless` |
| Noise settings | 12 | `66 17` | `67 17` | see above; `69 17` notifies changes | `NcAsm*ModeNcDualModeSwitchAsmSeamless` |
| Battery | 12 | `22 id` | `23 id` | `level charging` per unit; `25 id` notifies changes | `PowerRetStatus*Battery*` |

Battery `id` is `00` single, `01` left and right, `02` case, or `08`/`09`/`0A` for the threshold variants that append threshold bytes. OpenSoni picks the id from the support function list (`20`/`21`/`22`, or `28`/`29`/`2A` for threshold variants). Charging is `00` not charging, `01` charging, `03` charged (v2). A level above 100 means unknown.

Which other settings OpenSoni reads depends on the support function list. Those reads are read-only until the phase that adds their controls. See `crates/opensoni-proto/src/profile/v2.rs` for each selector and the header struct it follows.

On v1 the handshake reads protocol info (16-bit version), model, firmware and the support list (count, then single-byte IDs), then noise (`66 02`) and battery (`10 id`).

## Sound settings (v2, Phase 2)

All on table `12`. Each write is confirmed by its notification or, failing that, by reading the setting back. Layouts and the step maths come from mos9527's `ProtocolV2T1.hpp`, `HeadphonesV2.cpp` and `DetailsV2.hpp`.

| Setting | GET → reply | SET | Notify | Body | Support function |
| --- | --- | --- | --- | --- | --- |
| EQ capability | `50 00` → `51 00` | — | — | band count, step count, counted `(preset id, length-prefixed name)` list | `50` |
| EQ band info | `5A 00` → `5B 00` | — | — | count, then `(kind, u16 BE)`: `01` Hz, `02` kHz, `10` model-specific (Clear Bass) | `50` |
| EQ availability | `52 00` → `53 00` | — | `55 00` | `00` enabled, `01` disabled | `50` |
| EQ preset and steps | `56 00` → `57 00` | `58 00` | `59 00` | preset id, count, raw steps | `50` |
| DSEE | `E6 01` → `E7 01` | `E8 01` | `E9 01` | `00` off, `01` auto | `E2` |
| Connection priority | `E6 00` → `E7 00` (`E6 02` with `E3`) | `E8 00` / `E8 02` | `E9 00` / `E9 02` | `00` sound quality, `01` connection | `E1` / `E3` |
| Codec | `12 02` → `13 02` | — | `15 02` | `01` SBC, `02` AAC, `10` LDAC, `20` aptX, `21` aptX HD, `30` LC3 | `12` |

- Selecting a preset sends `58 00 preset 00` (an empty step list), as the reference client does. Editing bands sends the current preset id with every raw step, Clear Bass first. OpenSoni only edits bands on `Custom` (`A0`) and `User Setting 1–5` (`A1`–`A5`).
- Raw step → level: the offset is `(steps − 1) / 2` when the capability's band count matches the parameter (21 steps → −10…+10). Clear Bass is present when the parameter has one more value than the Hz entries in the band info.
- The WH-1000XM5 (2.5.1) reports 6 values, 21 steps and bands at 400 Hz, 1 kHz, 2.5 kHz, 6.3 kHz and 16 kHz after a Clear Bass slot.
- Headphones with `FIXED_MESSAGE` (`90`) can answer a change with `99 00 message action`. When `action` is `01` they wait for `98 00 message 01` (continue) or `98 00 message 00` (cancel).
- The headphones only report the codec. No source documents a command that chooses one, and the codec is negotiated by the computer's Bluetooth stack anyway, so OpenSoni switches it on the desktop: PipeWire offers one card profile per A2DP codec (`a2dp-sink-sbc`, `a2dp-sink-sbc_xq`, `a2dp-sink-aac`, `a2dp-sink` for LDAC on the XM5), and `opensoni-audio` selects one with `pactl set-card-profile bluez_card.<ADDRESS> <profile>`. The headphones should then report the new codec with `15 02` (not yet observed). LDAC may not be offered while the priority is "connection".
- TODO(protocol): the `PriorMode` low-latency value (`02`) isn't tied to any support function or client code, so OpenSoni doesn't offer it. v1 EQ, DSEE and priority writes aren't implemented.

## Behaviour settings (v2, Phase 3)

Layouts from `ProtocolV2T1.hpp` / `ProtocolV2T2.hpp` in mos9527/SonyHeadphonesClient; the writes match what its client sends in `src/HeadphonesV2.cpp`. On/off bytes use `OnOffSettingValue` / `GsSettingValue`: `00` on, `01` off.

| Setting | Table | GET → RET | SET | NTFY | Body | Support function |
| --- | --- | --- | --- | --- | --- | --- |
| Speak-to-Chat | T1 | `F6 0C` → `F7 0C` | `F8 0C on preview` | `F9 0C` | preview is always sent off, as the reference client does | `FC` (`SMART_TALKING_MODE_TYPE2`) |
| Speak-to-Chat options | T1 | `FA 0C` → `FB 0C` | `FC 0C sensitivity timeout` | `FD 0C` | sensitivity `00` auto, `01` high, `02` low; timeout `00` short, `01` standard, `02` long, `03` never | `FC` |
| Pause when taken off | T1 | `F6 01` → `F7 01` | `F8 01 on` | `F9 01` | | `F1` |
| Auto power off | T1 | options `20 05` → `21 05 count ids…`; value `26 05` → `27 05` | `28 05 current last` | `29 05` | ids `00` 5 min, `01` 30 min, `02` 60 min, `03` 180 min, `04` 15 min, `10` when taken off, `11` never; `last` is sent back as read | `25` |
| NC/AMB button | T1 | `66 30` → `67 30` | `68 30 function` | `69 30` | `01` NC→AMB→off, `02` NC↔AMB, `03` NC↔off, `04` AMB↔off | `69` |
| General setting (boolean) | T1 | name `D0 slot 01` → `D1 slot`; value `D6 slot` → `D7 slot 00 on` | `D8 slot 00 on` | `D9 slot` | slot `D1`–`D4`; the headset names each slot | `D1`–`D4` |
| Voice guidance | T2 | `46 01` → `47 01 on language` | `48 01 on` | — | confirmed by readback | `41` |

- The WH-1000XM5 (2.5.1) names slot `D1` `TOUCH_PANEL_SETTING` and slot `D2` `MULTIPOINT_SETTING` (with summary `MULTIPOINT_SETTING_SUMMARY_LDAC_AVAILABLE`), so OpenSoni uses the general setting for multipoint. The T2 source switch (`36 01` → `37 01`, raw `01` on the XM5) has no documented enum and stays read-only.
- Writes that change the connection can raise an alert (`99 00 message action`), for example `06`/`07` for multipoint and `0A`–`0D` for the touch panel. The app shows these in its banner and the CLI asks before answering.
- Not documented in the sources, so not implemented: switching/connecting/disconnecting paired devices on the XM5 variant, and the v1 (XM3) behaviour writes.

## Events and logs (v2, Phase 4)

Layouts from `ProtocolV2T1.hpp` / `ProtocolV2T2.hpp` in mos9527/SonyHeadphonesClient. What was seen on the wire comes from its [pull request 63](https://github.com/mos9527/SonyHeadphonesClient/pull/63) by phedoreanu, on a WH-1000XM6 with firmware 27.02. The XM5 advertises everything here. From one with firmware 2.5.1, the action log and a sound pressure reply without a level have been recorded, see below. TODO(protocol): record the rest. `opensoni frames --logs` prints the messages as they come in.

| What | Table | Message | Body | Support function |
| --- | --- | --- | --- | --- |
| Turn a log on or off | T1 | SET `C4 log off`, answered only by an ACK | log `00` action, `01` operation; `00` on, `01` off | `C1` action, `C2` operation |
| Operation log entry | T1 | NTFY `C9 01` | key and value, count, then a key and value per detail; all of them length-prefixed strings | `C2` |
| Action log message | T1 | NTFY `C9 00` | 16-bit big-endian length, then text in JSON | `C1` |
| Speak-to-Chat hears you | T1 | NTFY `F5 0C on effect` | effect `01` started, `00` ended | `FC` |
| Sound pressure | T2 | GET `5A id` → RET `5B id level cause` | dB, or `FF` (XM5: `00`) for no reading; cause `00` not playing, `01` in a call, `02` taken off | `50`–`53` for id `00`–`03` |

- The XM6 logs `unitRemove` when it's taken off and `unitWear` when it's put back on, with an empty value and no details. It repeats old entries right after connecting, so OpenSoni ignores the first three seconds. Other keys don't change anything.
- OpenSoni turns the operation log on when "Pause when taken off" or the listening log needs it, and leaves it on until the headphones disconnect. Only `opensoni frames --logs` turns on the action log. An XM5 sends it once after connecting: usage counters in JSON, such as `{"v":"M9","logs":[{"key":"AutoPause","val":"58"}]}`.
- In an 87-second recording with both logs on, an XM5 sent no operation log entry, although the media players paused and started again. Nobody noted when it was taken off, so TODO(protocol): confirm that it doesn't report that.
- While a player was playing, an XM5 answered every `5A 00` with `5B 00 00 03`. Cause `03` isn't in the reference, and OpenSoni takes level `00` as no reading. TODO(protocol): find out whether an XM5 ever gives a level.
- T2 `F2 00` → `F3 00 status` also tells whether the headphones are worn. The XM6 answers it without advertising it. OpenSoni only asks for what headphones advertise, so it doesn't use this.
- With a second device connected (multipoint), the XM6's own pause only reaches that device.

### Quick Access

Not implemented. The XM5 advertises `QUICK_ACCESS` (T1 `FD`) and `QUICK_ACCESS_EASY_SETTING` (T2 `F2`). The reference has the settings behind the first one, on T1 with inquiry `0D`: which button it is and what each kind of press can do (`F0 0D` → `F1 0D`), and what each does now (`F6 0D` → `F7 0D`, written with `F8 0D`). The button is `00` L/R, `01` NC/AMB or `02` a button of its own. The NC/AMB button setting OpenSoni writes (`68 30`) has no value for Quick Access, so it has to be assigned in Sony's app.

TODO(protocol): no source documents a message for a press. [Phase 4](PHASE_4.md#gesture-actions) has the steps for finding out.

## Fixtures

| Fixture | Origin |
| --- | --- |
| `crates/opensoni-transport/fixtures/wh-1000xm5-2.5.1.txt` | Read-only GETs sent by OpenSoni to a WH-1000XM5 on firmware 2.5.1. The paired-device line is synthetic (an empty list) so no real Bluetooth addresses are committed. |
| WH-1000XM3 4.5.2 support list (`profile.rs` tests) | mos9527/SonyHeadphonesClient test capture `CONNECT_RET_SUPPORT_FUNCTION`, packet 000023. |
| `crates/opensoni-audio/fixtures/pactl-17-wh1000xm5-cards.json` | `pactl --format=json list cards` (pactl 17.0, PipeWire) with a WH-1000XM5 connected, trimmed to the Bluetooth card; the address is replaced by `AA:BB:CC:DD:EE:FF`. |
| WF-1000XM5 6.1.0 earbud and case battery (`opensoni-core` tests) | mos9527/SonyHeadphonesClient test captures `POWER_RET_STATUS`, packets 000131 and 000135. |
| WF-1000XM5 6.1.0 sound pressure (`profile.rs` tests) | mos9527/SonyHeadphonesClient test capture `SAFE_LISTENING_RET_EXTENDED_PARAM`, packet 000138: no reading, not playing. |
| WH-1000XM5 2.5.1 sound pressure (`profile.rs` tests) | Recorded by OpenSoni while a player was playing: level `00`, cause `03`. |
| WH-1000XM6 27.02 `unitRemove` log entry (`events.rs` tests) | The bytes quoted in mos9527/SonyHeadphonesClient pull request 63. |

Frames nobody has captured yet are built by hand in the field order of the reference, and their tests say "synthetic".

## Not implemented yet

- TODO(protocol): wind noise reduction. The XM5's `17` noise block has no wind field, and the sources don't document a separate wind control for this model. Other noise inquiry types (for example on WF-1000XM5 and WH-1000XM6) aren't implemented, so those models show no noise controls yet.
