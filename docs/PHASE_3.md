# Phase 3: behaviour

**Status: implemented and tested on fake (2026-12-19); waiting for hardware checks.** Phases 0–2 are done. See [the implementation plan](IMPLEMENTATION_PLAN.md) for the full protocol inventory and [the support matrix](SUPPORT.md) for what works today.

Phase 3 makes the headset's behaviour settings writable. OpenSoni already reads every one of them on connect (`opensoni info`), so this phase adds the writes, the app controls and the CLI subcommands. Target: WH-1000XM5, firmware 2.5.1, MDR v2 (`0x03002016`, T1 + T2).

## Scope

| Feature | What the user gets | Read on the XM5 today | Write path (from the sources) |
| --- | --- | --- | --- |
| Speak-to-Chat | On/off, sensitivity, return timeout | T1 `F6 0C → F7 0C`, options `FA 0C → FB 0C` | `F8 0C` / `FC 0C`, notifications `F9` / `FD`. TODO(protocol): confirm the XM5's options subtype (sensitivity, return time) and its valid values before writing them. |
| Wearing detection / auto-pause | Pause when the headphones come off, resume when they go back on | T1 `F6 01 → F7 01` | `F8 01`, notification `F9 01`. |
| Auto power off | Off after an idle time, when taken off, or never | T1 options `20 05 → 21 05` (2 choices: `10`, `11`), value `26 05 → 27 05` | `28 05`, notification `29 05`. Offer only the choices the headset lists. |
| Touch panel | Touch panel on/off | General setting slot `D1` (`TOUCH_PANEL_SETTING`), value `D6 D1 → D7 D1` | `D8 D1`, notification `D9 D1`. Expect alerts (`CAUTION_FOR_DISABLE_TOUCH_SENSOR_PANEL…`); the Phase 2 alert banner handles them. |
| NC/AMB button | What the NC/AMB button does | T1 `66 30 → 67 30` (currently `02`) | `68 30`, notification `69 30`. Labels come from the capability family `60 30 → 61 30`. Offer only the values the headset reports. |
| Multipoint | Two-device connection on/off | General setting slot `D2` (`MULTIPOINT_SETTING`), value `D6 D2 → D7 D2`; T2 source switch `36 01 → 37 01` | `D8 D2` and/or T2 `38 01`. TODO(protocol): settle which of the two the XM5 uses for Sony's multipoint toggle, and record the reconnect and alert behaviour, before writing either. |
| Paired / connected devices | List of paired devices, which ones are connected | T2 `36 02 → 37 02` | Read-only in this phase. Connect/disconnect/switch (`3C`) only if the sources document the XM5 variant; otherwise TODO(protocol). |
| Voice guidance | Spoken prompts on/off; language shown | T2 `46 01 → 47 01` | `48 01`. No notification is documented, so confirm by readback. Volume: the reference XM5 matrix reports it unsupported, so it stays hidden. Language transfers are out of scope. |

While testing Speak-to-Chat, also record whether the headset sends a notification when Speak-to-Chat actually triggers, not just when the setting changes. If it does, that becomes a "you're speaking" event in Phase 4. If it doesn't, write it down as not available.

The swipe/tap layout on the XM5 touch panel is fixed in firmware. Custom gesture actions are a desktop feature and live in [Phase 4](PHASE_4.md#gesture-actions).

## Increments

Each one is a small, separately checked step:

1. **Proto**: typed SET builders for each row above, with byte fixtures that cite the serializer path. Parsers already exist from Phase 1.
2. **Emulator**: the fake XM5 applies these writes, updates its stored GET reply and sends the matching notification. It can also inject unsolicited notifications, for example Speak-to-Chat switched on from the headset.
3. **Core**: `set_speak_to_chat`, `set_auto_pause`, `set_auto_power_off`, `set_general` (touch panel, multipoint), `set_noise_button`, `set_voice_guidance`. Each one checks the value against the reported capability, then confirms by notification or readback, reusing the Phase 2 `write_setting` path and the alert flow.
4. **CLI**: one subcommand per feature. With no argument it reads; with an argument it writes, e.g. `opensoni stc on`, `opensoni auto-off 11`, `opensoni touch off`.
5. **App**: a Behaviour section, shown only for supported features, in the existing minimal style.
6. **Docs**: `SUPPORT.md` rows, plus `PROTOCOL.md` entries for each command.

Multipoint goes last because it can drop or move the connection.

## Acceptance

- The fake checks that only values the headset advertises are accepted, that writes are confirmed, that unsolicited notifications update the state, and that alerts work.
- On the XM5, the user checks each supported option against the headset and Sound Connect, and then the original settings are restored.
- Multipoint and device tests keep the current pairings and record what actually happens on reconnect.
- `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo clippy -p opensoni-app --all-targets -- -D warnings`, `cargo test` and `cargo build -p opensoni-app` pass.
- Only the user marks anything `verified on hardware`.

## Resolved during implementation

- **Speak-to-Chat options subtype**: the XM5 lists support function `FC` (`SMART_TALKING_MODE_TYPE2`), and the reference client writes the type 2 layout (`sensitivity, timeout`) under exactly that function.
- **Multipoint**: the XM5 itself names general setting slot `D2` `MULTIPOINT_SETTING`, so the toggle uses the general setting write (`D8 D2 00 on`). The T2 source switch stays read-only.
- **Auto power off**: the XM5 uses the wearing-detection variant (`28 05`) with options `10` (when taken off) and `11` (never). The last timer is sent back as read.

## Known gaps

- Speak-to-Chat triggering: the reference has a message for it after all (T1 `F5 0C`), which [Phase 4](PROTOCOL.md#events-and-logs-v2-phase-4) uses. TODO(protocol): record it from the XM5 by talking with Speak-to-Chat on while `opensoni frames` runs.
- Device switching, connecting and disconnecting: TODO(protocol) for the XM5 variant.
- v1 (WH-1000XM3) behaviour writes: the v1 auto power off write opcode differs between the generated code (`F8`) and the XM3 notes (`FC`). This stays a TODO(protocol) until there's a fixture.
