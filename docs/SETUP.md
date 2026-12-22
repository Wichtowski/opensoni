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

## Capturing traffic from the official app

New commands come from watching what Sony's Android app sends:

1. Android: Developer options → enable **Bluetooth HCI snoop log**, toggle Bluetooth off and on.
2. Change one setting in the app, note the time.
3. `adb bugreport` and pull `btsnoop_hci.log` from the archive.
4. Open it in Wireshark, filter on `btrfcomm`, and find the frames starting with `3E`.

Captures include your device's Bluetooth address. Keep them in `captures/` (git-ignored) and strip addresses before sharing.
