# Setup

## 1. Rust

GPUI tracks the latest stable Rust, and older toolchains fail to build it (for example on `gpui-macros`). The repo's `rust-toolchain.toml` pins the `stable` channel, so just keep it current:

```sh
rustup update stable
```

## 2. System packages

### Arch Linux

```sh
sudo pacman -S --needed base-devel clang pkgconf \
  bluez bluez-utils dbus \
  wayland libxkbcommon libxkbcommon-x11 libxcb vulkan-icd-loader vulkan-headers \
  fontconfig freetype2 alsa-lib
sudo systemctl enable --now bluetooth
```

Install the Vulkan driver for your GPU as well (`vulkan-radeon` for AMD, `vulkan-intel` for Intel, `nvidia-utils` for NVIDIA).

### Debian / Ubuntu (this is also what CI uses)

```sh
sudo apt install build-essential clang pkg-config \
  libdbus-1-dev bluez \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libvulkan-dev \
  libfontconfig1-dev libfreetype-dev libasound2-dev
```

### Windows and macOS

The CLI and app build, but there's no Bluetooth backend yet, so only `demo` works. For the app: on Windows, the MSVC build tools; on macOS, Xcode.

## 3. Check it works

```sh
cargo test
cargo run -p opensoni-cli -- demo
cargo run -p opensoni-app
```

The first app build compiles GPUI and takes a few minutes.

## 4. Talking to real headphones (Linux)

1. Pair the headphones in your desktop's Bluetooth settings (or with `bluetoothctl`).
2. `cargo run -p opensoni-cli -- list` should show them with their protocol version.
3. `cargo run -p opensoni-cli -- -vv noise nc` logs the traffic while switching modes.

If nothing happens, run with `-vvv` and check `journalctl -u bluetooth` for profile errors.

## 5. Tools for the desktop features (Linux)

Some features use tools that come with PipeWire. Many desktops have them already, and the app tells you when one is missing.

| Tool | What it's for | Debian / Ubuntu | Arch Linux |
| --- | --- | --- | --- |
| `pw-dump` | Call profile and listening log. "Pause when taken off" uses it to leave music on the speakers alone | `pipewire-bin` | `pipewire` |
| `wpctl` or `pactl` | The "Mute microphone" gesture | `wireplumber` or `pulseaudio-utils` | `wireplumber` or `libpulse` |
| `pactl` | Switching codecs | `pulseaudio-utils` | `libpulse` |

BlueZ gives the headphones' media keys to the program that asks first. If gestures don't arrive, that may be `mpris-proxy`. The Automation page says so when it's running, and `systemctl --user disable --now mpris-proxy` stops it if it runs as a service.

The Automation page saves its settings in `~/.config/opensoni/automation.json`. The app reads that file when it starts and replaces it when you change something on the page, so quit the app before you edit it. Apps go by their ID in there, such as `org.mozilla.firefox`, not by the name on the page.

## Capturing traffic from the official app

New commands come from watching what Sony's Android app sends:

1. Android: Developer options → enable **Bluetooth HCI snoop log**, toggle Bluetooth off and on.
2. Change one setting in the app, note the time.
3. `adb bugreport` and pull `btsnoop_hci.log` from the archive.
4. Open it in Wireshark, filter on `btrfcomm`, and find the frames starting with `3E`.

Captures include your device's Bluetooth address. Keep them in `captures/` (git-ignored) and strip addresses before sharing.
