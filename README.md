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
| 720–1039 px | **Split**: the compact column on the left, tabs for Sound, Behaviour, Devices and About on the right |
| 1040 px and up | **Sidebar** (the default 1120 × 700 window): navigation on the left, one section at a time |
| 1400 px and up, 760 px tall | **Dashboard**: every group as a tile |

**Compact view** and **Open full window** switch between 360 × 640 and 1120 × 700.

On Linux, enable **Keep running in system tray** (under About) to close the window while OpenSoni stays running. Click the tray icon to select **Cancel**, **Ambient**, or **Off**, reopen OpenSoni, or quit. **Keyboard shortcuts** (also under About) registers global shortcuts through your desktop's shortcut settings: cycle Cancel/Ambient, each noise mode, next EQ preset and Speak-to-Chat on/off. **Low battery warning** shows a desktop notification at 10, 20 or 30%. **App profiles** (under About, KDE Plasma only for now) switches noise control or the EQ preset while a chosen app is in front, then puts your own settings back. The window title shows the battery while connected. On a WH-1000XM5, the Behaviour page opens with a picture of the headphones and callouts for the touch panel, Speak-to-Chat, pause when taken off and battery; click a callout to switch it (a WH-1000XM4 picture is ready too, for when that model is supported). **Headphones colour** (under About) picks the black or white picture; **About → Credits & licences** lists the attributions.

## Scripts and status bars

While the app runs, it owns the headphones, and every `opensoni` subcommand goes through it, so the CLI works with the app open. Without the app, the CLI connects itself for the length of the command.

```sh
opensoni status                  # WH-1000XM5 · battery 42% · Noise cancelling · EQ Speech · LDAC
opensoni status --json           # versioned JSON, also without headphones
opensoni status --json --watch   # one JSON line per change; with the app running it just listens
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
  opensoni-ipc/        the app's socket API and the status schema
  opensoni-cli/        `opensoni` command
  opensoni-app/        GPUI desktop app
tools/render/          Blender script for the headphone pictures (WH-1000XM5, WH-1000XM4)
docs/
  SETUP.md             toolchain and system packages
  PROTOCOL.md          what we know about the wire protocol, and where it comes from
```

Only `opensoni-transport` touches OS Bluetooth APIs, and only `opensoni-app` touches GPUI.

## Credits

The protocol work stands on [Plutoberth/SonyHeadphonesClient](https://github.com/Plutoberth/SonyHeadphonesClient) and [mos9527/SonyHeadphonesClient](https://github.com/mos9527/SonyHeadphonesClient), both MIT-licensed. UI built with [GPUI](https://gpui.rs).

The WH-1000XM5 pictures are renders of ["Sony wh 1000xm5"](https://sketchfab.com/3d-models/sony-wh-1000xm5-6012e71450874d7594968a607d9fffce) by Angelica_Andreasson, and the WH-1000XM4 pictures are renders of ["SONY headphone WH-1000XM4"](https://sketchfab.com/3d-models/none-f90f76c75d8143eb97eb49844050aa26) by Chizuko V. Both are licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) and modified (matte materials, recoloured black and white versions). They stay under that licence; see [the notice](crates/opensoni-app/assets/headphones/NOTICE.md). `tools/render/render.py` re-renders them in Blender from the downloaded models.

OpenSoni is an independent project. It isn't affiliated with or endorsed by Sony. "Sony" is used only to describe compatible hardware.

## Licence

MIT
