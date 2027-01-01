# Phase 4: desktop extras

**Status: implemented and tested on fake (2026-12-24); waiting for hardware checks.** The [known gaps](#known-gaps) list them. The process model was decided on 2026-12-19 (see below). See [the implementation plan](IMPLEMENTATION_PLAN.md) and [Phase 3](PHASE_3.md).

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
| Tray with the window closed | tested on fake (by hand) | Menu, tooltip, noise modes, a profile, headphones that leave and return, opening the window again and quitting, with a made-up tray host and an XM5 on a made-up BlueZ. |
| Low-battery notification | implemented, logic tested | `org.freedesktop.Notifications` through `notify-rust`. Off, 10, 20 or 30%, saved in `~/.config/opensoni/low-battery`. |
| Global hotkeys | implemented | Six portal shortcuts; only the original cycle suggests keys. Not yet tried against the KDE portal. |
| Per-app profiles | tested on fake (demo app under X11) | `opensoni-desktop` crate and the Automation page, which shows apps by the name in their desktop entry. Settings in `~/.config/opensoni/automation.json`; what still has to be put back on the headphones in `~/.local/state/opensoni/restore.json`. Quitting puts it back, also with Ctrl+C or SIGTERM, and after a crash the next connection does. The focus was also followed on real compositors, in containers: sway 1.10.1, KWin 6.3.6, which got the script again after a crash, and a Plasma 6.8.4 session. On KDE, a dialog counts as the app it was opened from, even when another program shows it, as with KDE's file picker. Panels, menus and KRunner leave the app in front. A dialog that doesn't say which window it belongs to still counts as an app of its own. GNOME (Mutter 48.7, with Xwayland running) and Weston 14 show as unavailable. |
| Call profile | tested on fake (demo app and a private PipeWire) | Microphone use comes from `pw-dump --monitor`; level meters, recordings of the output and PipeWire's own filters don't count. Starts with noise cancelling and the Speech preset. |
| Gesture actions | media keys tested on fake (demo app, a made-up BlueZ and media players) | "Gestures" on the Automation page, for every app or a single one; see [Gesture actions](#gesture-actions). Not yet tried with a real BlueZ. Quick Access as a button is a TODO(protocol) that needs the headphones; the recording steps are there, and `opensoni frames --logs` is tested on fake. |
| Speak-to-Chat event | tested on fake | `speak_to_chat.active` in `status --json --watch` and the socket API. The message (T1 `F5 0C`) comes from the reference; TODO(protocol): record it from an XM5. |
| Wear-based media control | tested on fake (demo app and made-up media players) | "Pause when taken off" on the Automation page. Uses the operation log the XM5 advertises (T1 `C2`). Its wear entries were only seen on an XM6 so far; an 87-second recording from an XM5 has none. TODO(protocol): confirm that with auto-pause off. Music on the speakers plays on where PipeWire can tell. |
| Listening log | tested on fake (demo app and a private PipeWire) | "Listening log" on the Automation page. One entry per day in `~/.local/share/opensoni/listening.json`, readable only by the user. Time counts while an app plays to the headphones, unless they reported being taken off. Loudness is read once a minute if the headphones advertise it (T2 `5A`). The XM5 does, but has only answered without a level so far (`5B 00 00 03`). |

## Process model (decided)

Only one process can own the headset's control channel, because the Bluetooth profile UUID can only be registered once. The user asked for the recommended options on 2026-12-19:

- **The running app is the single device owner.** That covers both the window and the tray.
- **One socket.** The single-instance socket grows into the API socket. It moves to `$XDG_RUNTIME_DIR/opensoni/app.sock`, in a `0700` directory the app creates and whose owner it checks. The protocol is versioned JSON lines (one request, one reply per line, with a size limit). Today's `show` request becomes one of its requests, and an old `show` client keeps working.
- **The CLI goes through the app when it's running.** Every subcommand, not just `status`, sends typed commands over the socket. This ends "UUID already registered" when the app is in the tray.
- **The CLI connects itself when the app isn't running.** It opens its own short session, as it does today, so scripts work without the app. Status bars that poll often should use `status --json --watch`, which subscribes to the app's updates instead of reconnecting every time.
- **Foreground app detection, desktop by desktop.** KWin scripting over D-Bus on KDE Plasma, `wlr-foreign-toplevel` on wlroots compositors, and X11 `_NET_ACTIVE_WINDOW` under X11. Elsewhere (for example GNOME without an extension), per-app profiles show as unavailable rather than half-working.
- **Hotkeys** stay on the XDG GlobalShortcuts portal, which the noise-cycle shortcut already uses.

## Gesture actions

The XM5's touch panel layout is fixed in firmware: tap for play/pause, swipe for track and volume, cover for Quick Attention. Phase 3 only exposes the on/off and preset choices Sony allows. Phase 4 adds custom actions on the desktop side, in this order:

1. **Investigate Quick Access as a dedicated button.** Sony's app can make the NC/AMB button the Quick Access button, which then opens an app on the phone when pressed [two or three times quickly](https://helpguide.sony.net/mdr/wh1000xm5/v1/en/contents/TP1000562272.html). If such a press sends a message over the control channel OpenSoni already holds, it can be a spare button with any action, and no normal function is lost. TODO(protocol): this is still open, because it takes the headphones and Sony's app. The sources document [the settings](PROTOCOL.md#quick-access) but no message for a press. The likeliest place for one is a log, which the headphones only send when asked. To find out:
   1. In Sony's app, note what the NC/AMB button does now, then make it the Quick Access button.
   2. Quit OpenSoni, also from the tray, and run `opensoni frames --logs | tee quick-access.txt`.
   3. Take the headphones off and put them back on. Then say something with Speak-to-Chat on. Lines marked `# operation log:` and `# Speak-to-Chat` show that recording works, and settle what an XM5 reports about both.
   4. Press the button once, twice and three times, about five seconds apart, and repeat that. Sony's guide doesn't say whether the phone has to be connected, so try it both ways.
   5. Stop with Ctrl+C and put the setting back in Sony's app.
   6. Lines that only follow two or three presses are the button. Keep them with their origin as a test in `crates/opensoni-proto/src/events.rs`, without the line marked as naming your paired devices. If there are none, note that here: then Quick Access can't be a button for OpenSoni.
2. **Remap media keys.** Tap and swipe gestures reach Linux as AVRCP media keys. OpenSoni can run user actions instead (noise mode, mic mute, a command), optionally per app profile.
   - The plan was to read BlueZ's input device, which needs `/dev/input` access. OpenSoni registers as a media player with BlueZ instead (`org.bluez.Media1.RegisterPlayer`, open to every user). BlueZ offers each key to that player first, and OpenSoni only claims the keys that have an action. All others go their usual way, and nothing needs elevated rights, on Wayland or X11.
   - BlueZ asks only the player that registered first. That can be `mpris-proxy` or PipeWire's dummy player (`bluez5.dummy-avrcp-player`, off by default), and then no gesture arrives. The page says so when `mpris-proxy` is running.
   - Volume swipes can't be remapped. The headphones change the volume themselves and only report the new level.
   - A remapped gesture loses its normal function. The XM5 has no triple tap, so patterns are detected on the desktop: two presses within 400 ms, adjustable from 200 to 1200 ms.
   - If only the double press has an action, a single one still reaches the media player, but that much later, and only players with MPRIS support get it.
   - Actions are always opt-in, per gesture. Commands come from the clipboard through the page or from `automation.json`, never over the socket.

Out of scope: speech recognition and assistants inside OpenSoni (a separate app could use the socket API), voice assistants, Spotify Tap or any other internet service behind Quick Access.

## Acceptance

- Fake compositor events check debounce and profile restoration.
- `status --json` is checked with and without a connected device.
- The tray still works with the window closed.
- Socket permissions and message size limits are tested.
- Gesture actions: the Quick Access investigation records its frames as a fixture or ends as a TODO(protocol). Media-key remapping is tested with synthetic input events.
- The same cargo checks as every phase pass. Only the user marks anything `verified on hardware`.

## Known gaps

These need the headphones. [The checklist](HARDWARE_CHECKS.md) has the steps, also for everything from the earlier phases:

- What an XM5 sends when it's taken off, when Speak-to-Chat hears you and when the Quick Access button is pressed. The [recording steps](#gesture-actions) cover all three.
- Whether an XM5 ever gives a sound pressure. So far it only answered without a level. Turn the listening log on, play something for two minutes and look for `sound_pressure` in `opensoni status --json`.
- Gestures with a real BlueZ. "Gestures" on the Automation page shows the last one that arrived.
- The call profile during a real call. If the headphones switch their equaliser off meanwhile, OpenSoni only sets the noise mode.

These need a desktop that wasn't at hand:

- Global shortcuts through KDE's portal.
- The focused app on Plasma 5, where KWin keeps its scripts at another path. That part is only tested with a made-up KWin.
