# Hardware checks: WH-1000XM5

No feature is marked as verified on hardware yet; the tests run against fakes. Work through the list with real headphones and tick what works. Only the maintainer then changes a row in [SUPPORT.md](SUPPORT.md) to `verified on hardware`.

If a step fails, stop there, note the exact message and leave the box empty. You can do the parts on different days, but start each day with part 1 and end it with part 6.

## Before you start

- Connect the headphones to this computer. Keep the phone with Sound Connect nearby to compare values.
- Charge them above 30%.
- Quit OpenSoni if it's running, also from the tray.
- Install `jq`, build, and make a short name for the CLI:

  ```bash
  cargo build -p opensoni-cli -p opensoni-app
  alias os=target/debug/opensoni
  mkdir -p captures        # ignored by git
  ```

## 1. Read only

Nothing here changes a setting.

- [ ] `os list` shows the headphones as connected.
- [ ] `os status --json | jq . > captures/before.json` works. **Keep this file: it holds your original settings.**
- [ ] `os info` matches Sound Connect: model, firmware, battery, noise mode, EQ preset, Speak-to-Chat, auto power off, touch panel, multipoint.
- [ ] `os battery` matches Sound Connect, give or take a few percent.
- [ ] `os codec` shows the codec in use and the ones this computer can switch to.

## 2. One setting at a time

Change a setting, check it on the headphones and in Sound Connect, then change it back before the next one. `os <command>` without a value shows the current one.

- [ ] Noise: `os noise nc`, `os noise ambient --level 15`, `os noise ambient --level 15 --voice`, `os noise off`. Each one sounds right.
- [ ] Noise from the headset: press the NC/AMB button while `os status --watch` runs. The new mode appears.
- [ ] EQ: `os eq` lists the presets. `os eq --preset bright` is audible. Switch back to your own preset.
- [ ] EQ bands: only if you don't mind changing a custom preset. Note its levels from `os eq` first, then use `--bands` and put them back.
- [ ] `os dsee off`, `os dsee on`.
- [ ] `os stc on`, then talk: music pauses. `os stc off`.
- [ ] `os auto-pause off`, take the headphones off: music keeps playing. `os auto-pause on`: it pauses.
- [ ] `os auto-off never`, `os auto-off removed`.
- [ ] `os nc-button nc-off`, press the button twice, then restore your cycle.
- [ ] `os touch off`: swipes do nothing. `os touch on`. The headphones may ask for confirmation first; note the message.
- [ ] `os voice-guidance off`, `os voice-guidance on`.

These can interrupt the sound or the connection, so leave them until last:

- [ ] `os codec sbc`, then back to yours, such as `os codec ldac`. `os codec` shows the change.
- [ ] `os priority connection`, `os priority quality`. Note any question asked and whether the headphones reconnect.
- [ ] `os multipoint off`, `os multipoint on`. Note whether anything disconnects and whether both devices come back.

## 3. The app

Start it with `target/debug/opensoni-app`.

- [ ] The window title shows the model and battery.
- [ ] The Behaviour page shows the picture, and clicking a callout switches that setting.
- [ ] With the app running, `os noise nc` works and the window follows.
- [ ] About → Keep running in system tray, then close the window: the tray icon stays and its menu switches the noise mode.
- [ ] About → Start at login, then log out and in: the tray icon is there without a window, and the app connects to the headphones by itself.
- [ ] About → Keyboard shortcuts → Set shortcut: your desktop's dialog lists six actions. Give one a key and try it.
- [ ] About → Low battery warning: once the battery is at 30% or less, pick 30%. One notification appears, not several.
- [ ] Turn the headphones off and on: the app reconnects by itself.

## 4. Automation

Turn each of these on under Automation in the app, and off again before the next one.

- [ ] **App profiles.** They need KDE Plasma, a wlroots compositor such as Sway, or an X11 session. Elsewhere, such as on GNOME under Wayland, the page says why they can't work. Switch to another app for a few seconds, come back, pick it under "Add an app" and choose "Ambient sound" for it. Switching to that app changes the mode after about a second, and switching to a third app brings your own mode back.
- [ ] On KDE, the profile stays on while you open the launcher, KRunner or a file dialog in that app.
- [ ] While the profile is on, quit OpenSoni from the tray: your own mode comes back.
- [ ] **Call profile.** Join a call, or record something with any app. After about a second the headphones switch to noise cancelling and the Speech preset. About three seconds after the end, your own settings come back. If the headphones switch their equaliser off during a call, only the noise mode changes.
- [ ] **Pause when taken off.** First turn off the setting of the same name under Behaviour, so that the headphones don't pause by themselves. Play music and take them off: it pauses. Put them back on: it goes on.
- [ ] **Gestures.** Set "Next track twice" to "Switch noise mode". Two quick swipes to the next track switch the mode, a single one still skips the track, and the page names the last gesture.
- [ ] **Listening log.** Play something for two minutes. "Today" shows the time, and how loud it was if the headphones tell. `os status --json | jq .device.sound_pressure` then follows the volume, up to a minute behind. `null` means they gave no level, as an XM5 did so far.

## 5. What do the headphones report?

This answers open questions about the protocol. Quit the app first, also from the tray, because `frames` needs the headphones to itself. Then follow [the recording steps](PHASE_4.md#gesture-actions) with `os frames --logs | tee captures/events.txt`. They cover all three:

- [ ] **Taking them off.** First `os auto-pause off`, so that only OpenSoni could pause. A line marked `# operation log:` appears each time you take them off or put them back on.
- [ ] **Speak-to-Chat.** `# Speak-to-Chat started` appears when it hears you, and `# Speak-to-Chat ended` afterwards.
- [ ] **Quick Access button.** Some lines appear only after two or three presses.

No such line is a useful answer too: it means the headphones don't report that action. Leave out the line marked as naming your paired devices when you share a recording.

## 6. Put everything back

- [ ] `os status --json | jq . > captures/after.json; diff captures/before.json captures/after.json` shows no changed settings, only readings such as the battery, `worn` or `sound_pressure`.
