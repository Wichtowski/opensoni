# Hardware checks: WH-1000XM5

Everything here has only run against the fake device. Work through the list with real headphones and tick what works. Only the maintainer then changes a row in [SUPPORT.md](SUPPORT.md) to `verified on hardware`.

If a step fails, stop there, note the exact message and leave the box empty. You can run the parts on different days, but always start with part 1.

## Before you start

- Connect the headphones to this computer. Keep the phone with Sound Connect nearby to compare values.
- Charge them above 30%.
- Build, and make a short name for the CLI:

  ```bash
  cargo build -p opensoni-cli -p opensoni-app
  alias os=target/debug/opensoni
  mkdir -p captures        # ignored by git
  ```

## 1. Read only

Nothing here changes a setting.

- [ ] `os list` shows the headphones as connected.
- [ ] `os status --json > captures/before.json` works. **Keep this file: it holds your original settings.**
- [ ] `os info` matches Sound Connect: model, firmware, battery, noise mode, EQ preset, Speak-to-Chat, auto power off, touch panel, multipoint.
- [ ] `os battery` matches Sound Connect, give or take a few percent.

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

These two can drop the connection, so leave them until last:

- [ ] `os priority connection`, `os priority quality`. Note any question asked and whether the headphones reconnect.
- [ ] `os multipoint off`, `os multipoint on`. Note whether anything disconnects and whether both devices come back.

## 3. The app

Start it with `target/debug/opensoni-app`.

- [ ] The window title shows the model and battery.
- [ ] The Behaviour page shows the picture, and clicking a callout switches that setting.
- [ ] With the app running, `os noise nc` works and the window follows.
- [ ] About → Keep running in system tray, close the window: the tray icon stays and its menu switches the noise mode.
- [ ] About → Keyboard shortcuts → Set shortcut: the KDE dialog lists six actions. Give one a key and try it.
- [ ] About → Low battery warning: pick 30% when the battery is at or below 30%. One notification appears, not several.
- [ ] About → App profiles: turn it on, switch to another app for a second, come back and add it with Ambient. Switching to that app changes the mode after about a second; switching to a third app brings your own mode back.
- [ ] Turn the headphones off and on: the app reconnects by itself.

## 4. What do the headphones report?

These answer open protocol questions. Quit the app first (also from the tray), because `frames` needs the connection to itself. Start each recording, wait a few seconds, do the action three times about 5 seconds apart, then press Ctrl+C.

- [ ] **Speak-to-Chat trigger.** Turn it on, then `os frames | tee captures/stc.txt` and talk.
- [ ] **Taking them off.** `os frames | tee captures/wear.txt`, take them off and put them back on.
- [ ] **Quick Access button.** In Sound Connect, note what the NC/AMB button does and assign Quick Access to it. `os frames | tee captures/quick-access.txt` and press the button. Then restore the old assignment in Sound Connect.

An empty recording is a useful answer too: it means the headphones don't report that action.

## 5. Put everything back

- [ ] `os status --json > captures/after.json && diff captures/before.json captures/after.json` shows only battery changes.
