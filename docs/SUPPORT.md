# Support matrix

Status for each model and feature:

- **implemented**: code exists, unit tests pass against byte fixtures.
- **tested on fake**: a core test exercises it against the fake device or the fixture-backed emulator.
- **verified on hardware**: the maintainer tested it on real headphones, for example with [the checklist](HARDWARE_CHECKS.md). Only the maintainer sets this.
- **read-only**: OpenSoni reads and shows the value (`opensoni info`), but can't change it yet.
- **—**: not supported by the model, or not implemented for its protocol variant.

The UI and CLI show a control only when the connected headphones list the matching support function.

## Phase 1: foundations

| Feature | WH-1000XM5 (v2) | WH-1000XM3 (v1) | WF-1000XM5 (v2 earbuds) |
| --- | --- | --- | --- |
| Protocol info and command tables | tested on fake | tested on fake (reference fixture) | implemented |
| Model name and firmware version | tested on fake | tested on fake (reference fixture) | implemented |
| Support function list (capabilities) | tested on fake | tested on fake (reference fixture) | implemented |
| Read every supported setting on connect | tested on fake | tested on fake (reference fixture) | implemented |
| Apply unsolicited notifications to state | tested on fake (noise, battery) | tested on fake (noise) | implemented |
| Battery, single | tested on fake | tested on fake (reference fixture) | — |
| Battery, left / right / case | — | — | tested on fake (reference fixture) |
| Charging status | tested on fake | tested on fake (reference fixture) | tested on fake (reference fixture) |
| Noise cancelling / ambient / off | tested on fake | tested on fake (read, notify, ACK-only write) | — (different noise variant) |
| Ambient level and focus on voices | tested on fake | implemented | — |
| Ambient level range from the device | tested on fake | — (fixed 2–19) | — |
| Wind noise reduction | — (no separate control) | — | TODO(protocol) |

## Phase 2: sound

| Feature | WH-1000XM5 (v2) | WH-1000XM3 (v1) |
| --- | --- | --- |
| Codec (SBC, AAC, LDAC, aptX, LC3) | tested on fake | implemented (read) |
| Codec switching (desktop side, PipeWire card profile) | implemented | implemented |
| DSEE upscaling auto/off | tested on fake | — (v1 layout not implemented) |
| Sound quality vs connection priority | tested on fake | — (v1 layout not implemented) |
| Alerts raised by a setting change (confirm/cancel) | tested on fake | — |
| EQ preset selection | tested on fake | — (v1 layout not implemented) |
| EQ custom bands with labelled frequencies | tested on fake | — (v1 layout not implemented) |
| Clear Bass | tested on fake | — (v1 layout not implemented) |
| EQ availability | tested on fake | — |

## Phase 3: behaviour

| Feature | WH-1000XM5 (v2) | WH-1000XM3 (v1) |
| --- | --- | --- |
| Speak-to-Chat on/off | tested on fake | — |
| Speak-to-Chat sensitivity and timeout (type 2) | tested on fake | — |
| Changes made on the headset (Speak-to-Chat) followed live | tested on fake | — |
| Pause when taken off | tested on fake | — (v1 layout not implemented) |
| Auto power off (only the options the headset lists) | tested on fake | — (TODO(protocol): v1 write opcode) |
| NC/AMB button cycle | tested on fake | — |
| Touch panel on/off (general setting) | tested on fake | — |
| Multipoint on/off (general setting `MULTIPOINT_SETTING`) | tested on fake | — |
| Voice guidance on/off (T2, confirmed by readback) | tested on fake | — |
| Paired and connected device count | read-only | — |
| Source switch (raw value) | read-only | — |
| Switching, connecting or disconnecting a paired device | — (TODO(protocol)) | — |
| Voice guidance volume and language changes | — (unsupported on this model / out of scope) | — |

## Phase 4: events

An XM5 advertises these, but none has been seen working on one yet. [Events and logs](PROTOCOL.md#events-and-logs-v2-phase-4) says where the messages come from.

| Feature | WH-1000XM5 (v2) | WH-1000XM3 (v1) |
| --- | --- | --- |
| Speak-to-Chat hears you | tested on fake | — |
| Taken off and put back on (operation log) | tested on fake | — |
| Sound pressure | tested on fake (an XM5 answered, but without a level) | — |
| Quick Access button for actions of your own | — (TODO(protocol)) | — |

## Desktop

| Feature | Status |
| --- | --- |
| Tray icon: white headphones with the battery percentage over the pads, coloured green to red in 4% steps (StatusNotifierItem hosts) | implemented |
| Tray tooltip with model, battery and noise mode | tested on fake (by hand) |
| Tray menu (noise modes, open, quit), also with the window closed | tested on fake (by hand) |
| Start at login (XDG autostart entry), in the tray without a window if the app stays there; waits for a tray that is still starting | tested on fake (demo app) |
| One app per session: launching it again shows the running app's window | tested on fake |
| Socket API at `$XDG_RUNTIME_DIR/opensoni/app.sock`: versioned JSON lines, owner-only directory and socket, peer UID check, 64 KiB messages, old `show` line still accepted | tested on fake |
| CLI goes through the running app (every subcommand except `frames`, which needs the raw link) | tested on fake (demo app) |
| `opensoni status [--json] [--watch]`, status schema 1, with and without headphones | tested on fake |
| Battery in the window title | tested on fake (demo app) |
| Low battery notification at 10, 20 or 30% (once per drop, rearms after charging or +5%) | implemented; logic tested |
| Global shortcuts (XDG portal): cycle, each noise mode, next EQ preset, Speak-to-Chat | implemented |
| App profiles: noise mode and EQ preset while an app's window has the focus, put back afterwards. X11, KDE Plasma and wlroots compositors; unavailable elsewhere, such as on GNOME under Wayland | tested on fake (demo app); the focus also on real sway and Plasma 6 |
| Call profile: the same while an app records from a microphone (PipeWire) | tested on fake (demo app) |
| Gestures: play/pause, next and previous, once or twice, switch the noise mode, mute the microphone or run a command, for every app or a single one | tested on fake (demo app, made-up BlueZ) |
| Pause when taken off, on the desktop: pauses the media players that play (MPRIS) and starts them again | tested on fake (demo app) |
| Listening log: time per day and average loudness, only on this computer | tested on fake (demo app) |
| Profiles are put back when the app quits, also with Ctrl+C or SIGTERM, and after a crash at the next connection | tested on fake |
| `opensoni frames --logs`: also records the logs the headphones keep | tested on fake |
| Ambient level slider, written live while dragging; changes made during a write are queued, newest wins, and the panel doesn't dim | implemented |
| Equaliser as vertical sliders (drag or click; written on release) | implemented |
| Layout by window size: compact, split, sidebar and dashboard, following the "OpenSoni UI layout options" design | implemented |
| `OPENSONI_DEMO=1`: the app runs against the fake WH-1000XM5 from the test fixtures | implemented |
| Headphones picture on the Behaviour page with clickable callouts (touch panel, Speak-to-Chat, pause when taken off, battery); black or white, black by default. WH-1000XM5 and WH-1000XM4 (picture only; the XM4 protocol isn't covered yet, see the tables above) | tested on fake (demo app) for the WH-1000XM5; WH-1000XM4 picture implemented, not shown in the app yet |
| Codec chips and `opensoni codec <name>`: lists the card's A2DP profiles through `pactl` and switches between them | implemented |
