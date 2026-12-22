# Phase 4: desktop extras

**Status: in progress since 2026-12-21. Process model decided on 2026-12-19 (see below).** See [the implementation plan](IMPLEMENTATION_PLAN.md) and [Phase 3](PHASE_3.md).

Phase 4 is about desktop integration rather than new headset commands. Everything stays offline: no TCP listener and no internet access.

## Scope

| Feature | What the user gets | Notes |
| --- | --- | --- |
| Global hotkeys | Shortcuts for noise modes, EQ presets and other confirmed settings | Builds on the original noise-cycle shortcut (XDG GlobalShortcuts portal, ID `cycle-noise-mode`). Where the compositor doesn't offer the portal, say so instead of failing silently. |
| Per-app profiles | For example Ambient plus a voice EQ while a meeting app is focused, NC while a game is | Opt-in. Profiles match on desktop app IDs from supported compositor interfaces. When a profile starts, store a confirmed copy of the current settings; when it ends, restore only the settings the profile still owns. Debounce focus changes. |
| `opensoni status --json` | Battery, noise mode, EQ, codec and so on for scripts and status bars | Versioned schema. Works with and without a connected device. |
| Local socket API | Scripts can read state and send the same typed commands as the CLI | Per-user Unix socket under `$XDG_RUNTIME_DIR`, owner-only directory, bounded messages. |
| Battery in title and tray | Battery shown in the window title too | The tray icon and tooltip already show battery (done during Phase 1–2). |
| Gesture actions | Custom actions for headphone gestures | See [Gesture actions](#gesture-actions). |
| Speak-to-Chat event | A "you're speaking" event on the socket API that scripts can act on (pause media, mute a call app) | Only if Phase 3 finds that the headset reports Speak-to-Chat triggering. Low priority. |
| Wear-based media control | Pause desktop media (MPRIS) when the headphones come off, resume when they go back on | Needs wear events from the headset (TODO(protocol) for the XM5 until observed). Opt-in. |
| Low-battery notification | A desktop notification at a threshold the user picks | Uses the battery level OpenSoni already reads. |
| Call profile | Noise cancelling plus a voice EQ while an app uses the microphone, restored afterwards | Mic use is detected through PipeWire. Reuses the per-app profile restore rules. |
| Listening log | Local listening time and, if readable, sound pressure history | Safe-listening data is a TODO(protocol) for the XM5. Stays on this machine; no export or sync. |

## Progress

| Feature | State | Notes |
| --- | --- | --- |
| Local socket API | tested on fake | `opensoni-ipc` crate. Replaces `$XDG_RUNTIME_DIR/opensoni-app.sock` with `$XDG_RUNTIME_DIR/opensoni/app.sock`. |
| CLI through the app | tested on fake (demo app) | Every subcommand except `frames`, which needs the raw link and asks you to quit the app. `list` and codec switching never needed the control channel. |
| `opensoni status --json [--watch]` | tested on fake | Schema 1. Without the app, `--watch` holds its own session and ends when the headphones disconnect. |
| Battery in title | tested on fake (demo app) | `WH-1000XM5 · 42% — OpenSoni`. |
| Low-battery notification | implemented, logic tested | `org.freedesktop.Notifications` through `notify-rust`. Off, 10, 20 or 30%, saved in `~/.config/opensoni/low-battery`. |
| Global hotkeys | implemented | Six portal shortcuts; only the original cycle suggests keys. Not yet tried against the KDE portal. |
| Per-app profiles | tested on fake; tried live with KWin 6.8 and the demo device | KDE Plasma only so far. See [Per-app profiles](#per-app-profiles). |
| Call profile | not started | |
| Gesture actions | not started | Quick Access investigation needs the headphones. |
| Speak-to-Chat event | not started | Depends on whether the XM5 reports triggering (Phase 3 finding pending). |
| Wear-based media control | not started | TODO(protocol): wear events. |
| Listening log | not started | TODO(protocol): safe-listening data. |

## Process model (decided)

Only one process can own the headset's control channel, because the Bluetooth profile UUID can only be registered once. The user asked for the recommended options on 2026-12-19:

- **The running app is the single device owner.** That covers both the window and the tray.
- **One socket.** The single-instance socket grows into the API socket. It moves to `$XDG_RUNTIME_DIR/opensoni/app.sock`, in a `0700` directory the app creates and whose owner it checks. The protocol is versioned JSON lines (one request, one reply per line, with a size limit). Today's `show` request becomes one of its requests, and an old `show` client keeps working.
- **The CLI goes through the app when it's running.** Every subcommand, not just `status`, sends typed commands over the socket. This ends "UUID already registered" when the app is in the tray.
- **The CLI connects itself when the app isn't running.** It opens its own short session, as it does today, so scripts work without the app. Status bars that poll often should use `status --json --watch`, which subscribes to the app's updates instead of reconnecting every time.
- **Foreground app detection, desktop by desktop.** KWin scripting over D-Bus on KDE Plasma, `wlr-foreign-toplevel` on wlroots compositors, and X11 `_NET_ACTIVE_WINDOW` under X11. Elsewhere (for example GNOME without an extension), per-app profiles show as unavailable rather than half-working.
- **Hotkeys** stay on the XDG GlobalShortcuts portal, which the noise-cycle shortcut already uses.

## Per-app profiles

About → App profiles. Off by default. A profile belongs to one desktop app ID and can set noise control, an EQ preset, or both. Saved in `~/.config/opensoni/app-profiles.json`.

- **Finding the active app.** A KWin script reports the active window's desktop ID (never its title) over the session bus. The app only accepts reports from KWin itself, loads the script when profiles are on and unloads it when they're turned off or the app quits. wlroots and X11 aren't done yet; there the page says profiles need KDE Plasma.
- **When an app counts.** It has to stay in front for one second. Dialogs, menus, panels and OpenSoni's own window don't end a profile; the bare desktop does.
- **Restoring.** Before a profile changes a setting, the app remembers the user's value. Moving straight between two profiles keeps that first value. When the profile ends, only settings that still have the profile's value go back, so anything changed by hand in the meantime stays.
- **Limits.** The remembered values live in memory: quitting OpenSoni while a profile is on leaves the headphones on the profile's settings. If the app closes and OpenSoni is the next window in front, the profile stays on until another app is.

## Gesture actions

The XM5's touch panel layout is fixed in firmware: tap for play/pause, swipe for track and volume, cover for Quick Attention. Phase 3 only exposes the on/off and preset choices Sony allows. Phase 4 adds custom actions on the desktop side, in this order:

1. **Investigate Quick Access as a dedicated button.** The protocol defines Quick Access functions (`QUICK_ACCESS1`/`2`, Quick Access presets for assignable keys). If the NC/AMB button set to Quick Access sends a message over the control channel OpenSoni already holds, it can be a spare button with any action, and no normal function is lost. TODO(protocol): the sources don't document such a message. To check, assign Quick Access, record the incoming frames while pressing the button, then restore the setting. This is only a hypothesis until those frames are seen.
2. **Fall back to remapping media keys.** Tap and swipe gestures reach Linux as AVRCP media keys through a BlueZ input device. OpenSoni can catch them and run user actions (noise mode, mic mute, a command), optionally per app profile. Limits:
   - A remapped gesture loses its normal function. The XM5 has no triple tap, so patterns (for example two taps within 400 ms) are detected on the desktop.
   - On Wayland, reading raw input usually needs `/dev/input` access (the `input` group). Check what's available and show it in the UI rather than asking for elevated rights.
   - Actions are always opt-in, per gesture.

Out of scope: speech recognition and assistants inside OpenSoni (a separate app could use the socket API), voice assistants, Spotify Tap or any other internet service behind Quick Access.

## Acceptance

- Fake compositor events check debounce and profile restoration.
- `status --json` is checked with and without a connected device.
- The tray still works with the window closed.
- Socket permissions and message size limits are tested.
- Gesture actions: the Quick Access investigation records its frames as a fixture or ends as a TODO(protocol). Media-key remapping is tested with synthetic input events.
- The same cargo checks as every phase pass. Only the user marks anything `verified on hardware`.
