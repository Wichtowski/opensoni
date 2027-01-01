# OpenSoni

Control your Sony headphones from your desktop. Native, no account, no phone.

> **Status: early development.** The Linux panel discovers connected Sony headphones and reads their noise settings over Bluetooth. WH-1000XM5 uses the protocol v2 `0x17` noise-control layout.

<!-- TODO: 10-second GIF of the panel switching modes goes here -->

## What works today

| Piece | State |
| --- | --- |
| Frame codec (markers, escaping, checksum, streaming decoder) | Done, unit-tested |
| Stop-and-wait session (seq numbers, ACKs, retries) | Done, tested against a fake device |
| Noise cancelling / ambient sound, protocol v1 (WH-1000XM3 era) | Command bytes ported from the reference client, not yet hardware-tested |
| Protocol v2 noise control | Supports the `0x17` layout used by WH-1000XM5 |
| Linux transport (BlueZ) | Draft |
| Windows / macOS transports | Not started |
| GPUI panel | Automatic discovery and noise controls on Linux |
| Tray icon | Linux (StatusNotifierItem) |
| Automation: app and call profiles, gestures, pausing media, listening log | Linux. Tested against fakes, not yet with real headphones |

## Quick start

Install the system packages first: see [docs/SETUP.md](docs/SETUP.md).

```sh
cargo test                       # codec, session and fake-device tests
cargo run -p opensoni-cli -- demo   # full command flow against a fake device
cargo run -p opensoni-cli -- list   # paired Sony headphones (Linux)
cargo run -p opensoni-cli -- noise nc         # noise cancelling on the connected pair
cargo run -p opensoni-cli -- noise ambient --level 12 --voice
cargo run -p opensoni-app        # the GPUI app, auto-connects to available headphones on Linux
OPENSONI_DEMO=1 cargo run -p opensoni-app   # the app against a fake WH-1000XM5, no headphones needed
```

The app's layout follows the window size:

| Window width | Layout |
| --- | --- |
| under 720 px | **Compact**: one column with noise control, ambient level and a short summary, like a tray popover |
| 720–1039 px | **Split**: the compact column on the left, tabs for Sound, Behaviour, Devices, Automation and About on the right |
| 1040 px and up | **Sidebar** (the default 1120 × 700 window): navigation on the left, one section at a time |
| 1400 px and up, 760 px tall | **Dashboard**: every group as a tile |

**Compact view** and **Open full window** switch between 360 × 640 and 1120 × 700.

On Linux, enable **Keep running in system tray** (under About) to close the window while OpenSoni stays running. Click the tray icon to select **Cancel**, **Ambient**, or **Off**, reopen OpenSoni, or quit. **Start at login** starts OpenSoni when you log in: in the tray if it stays there, otherwise with its window. Your desktop starts the same file you turned it on from, so switch it off and on again after moving OpenSoni. **Keyboard shortcuts** (also under About) registers global shortcuts through your desktop's shortcut settings: cycle Cancel/Ambient, each noise mode, next EQ preset and Speak-to-Chat on/off. **Low battery warning** shows a desktop notification at 10, 20 or 30%. The window title shows the battery while connected. On a WH-1000XM5, the Behaviour page opens with a picture of the headphones and callouts for the touch panel, Speak-to-Chat, pause when taken off and battery; click a callout to switch it (a WH-1000XM4 picture is ready too, for when that model is supported). **Headphones colour** (under About) picks the black or white picture; **About → Credits & licences** lists the attributions.

**Automation** is what OpenSoni does by itself, on Linux. Everything is off until you turn it on:

- **App profiles** change the noise mode and the equaliser preset while an app's window has the focus, and put your own settings back afterwards. They work on X11, KDE Plasma and wlroots compositors such as Sway. GNOME on Wayland doesn't tell other apps which window has the focus, so they are unavailable there.
- **Call profile** does the same while an app records from a microphone.
- **Pause when taken off** pauses your media players when the headphones come off, and starts them again when they're back on.
- **Gestures** give play/pause, next and previous something else to do, once or twice in a row: switch the noise mode, mute the microphone or run a command, for every app or a single one.
- **Listening log** notes how long and how loud you listen each day. It stays on your computer.

Some of these need [tools that come with PipeWire](docs/SETUP.md#5-tools-for-the-desktop-features-linux).

## Scripts and status bars

While the app runs, it owns the headphones, and every `opensoni` subcommand goes through it, so the CLI works with the app open. Without the app, the CLI connects itself for the length of the command.

```sh
opensoni status                  # WH-1000XM5 · battery 42% · Noise cancelling · EQ Speech · LDAC
opensoni status --json           # versioned JSON, also without headphones
opensoni status --json --watch   # one JSON line per change; with the app running it just listens
```

A script can act on those lines. This one pauses your media when Speak-to-Chat hears you (it needs `jq` and `playerctl`):

```sh
opensoni status --json --watch |
  jq --unbuffered '.device.speak_to_chat.active == true' |
  while read -r speaking; do
    if [ "$speaking" = true ]; then playerctl pause; fi
  done
```

The app's socket is `$XDG_RUNTIME_DIR/opensoni/app.sock` (owner-only directory). It speaks JSON lines, one request and one reply per line, 64 KiB at most:

```text
{"v":1,"type":"status"}
{"v":1,"type":"watch"}
{"v":1,"type":"command","command":{"set":"noise","noise":{"mode":"ambient","level":12,"voice_focus":false}}}
{"v":1,"type":"command","command":{"set":"eq_preset","id":23}}
```

The commands and the status schema are documented in `crates/opensoni-ipc/src/lib.rs` and `status.rs`.

## Layout

```
crates/
  opensoni-proto/      pure codec, no I/O
  opensoni-transport/  one RFCOMM backend per OS + a fake device
  opensoni-core/       sessions, device state, events (no UI, no OS code)
  opensoni-audio/      codec switching through PipeWire or PulseAudio
  opensoni-ipc/        the app's socket API and the status schema
  opensoni-desktop/    automation on Linux: profiles, gestures, media, listening log
  opensoni-cli/        `opensoni` command
  opensoni-app/        GPUI desktop app
tools/render/          Blender script for the headphone pictures (WH-1000XM5, WH-1000XM4)
docs/
  SETUP.md             toolchain and system packages
  PROTOCOL.md          what we know about the wire protocol, and where it comes from
  HARDWARE_CHECKS.md   steps for trying everything with a real WH-1000XM5
```

Only `opensoni-transport` connects to the headphones, and only `opensoni-app` touches GPUI. `opensoni-desktop` gets the headphones' media keys from BlueZ.

## Credits

The protocol work stands on [Plutoberth/SonyHeadphonesClient](https://github.com/Plutoberth/SonyHeadphonesClient) and [mos9527/SonyHeadphonesClient](https://github.com/mos9527/SonyHeadphonesClient), both MIT-licensed. UI built with [GPUI](https://gpui.rs).

The WH-1000XM5 pictures are renders of ["Sony wh 1000xm5"](https://sketchfab.com/3d-models/sony-wh-1000xm5-6012e71450874d7594968a607d9fffce) by Angelica_Andreasson, and the WH-1000XM4 pictures are renders of ["SONY headphone WH-1000XM4"](https://sketchfab.com/3d-models/none-f90f76c75d8143eb97eb49844050aa26) by Chizuko V. Both are licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) and modified (matte materials, recoloured black and white versions). They stay under that licence; see [the notice](crates/opensoni-app/assets/headphones/NOTICE.md). `tools/render/render.py` re-renders them in Blender from the downloaded models.

OpenSoni is an independent project. It isn't affiliated with or endorsed by Sony. "Sony" is used only to describe compatible hardware.

## Licence

MIT
