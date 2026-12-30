# Screen luminosity

Luminosity and gamma for each screen on its own, for [Mochi](https://github.com/Xonex5/mochi).

Created by [Xonex5](https://github.com/Xonex5).

## Features

- A Screen luminosity card in the control center: pick a screen, then drag its luminosity and gamma. A click on a slider's icon puts it back to normal.
- Luminosity from `min_luminosity` (20% by default, settable from 5 to 90%) to 100%, and gamma from 0.5 to 5, set for one screen without touching the others.
- The levels are kept in `~/.local/state/mochi/gamma.json` and come back after a restart.
- Actions for keybinds and scripts, on the focused screen, one screen by name, or all of them.
- Works with night light: the warmth and each screen's level go into one gamma table.

## Requirements

Mochi's night light applies the levels with its `screen` action. No Mochi release has that action yet, 0.5.0 included: it is one commit, on the `nightlight-screen-levels` branch of [Xonex5/mochi](https://github.com/Xonex5/mochi/tree/nightlight-screen-levels), which is built on 0.4.8 and not merged upstream. So you need:

- a Mochi built with that commit;
- the `nightlight` module enabled.

The commit applies to 0.5.0 as it is. To build `mochid` with it:

```sh
git clone --branch v0.5.0 https://github.com/DavidutzDev/mochi
cd mochi
git fetch https://github.com/Xonex5/mochi nightlight-screen-levels
git cherry-pick --no-commit FETCH_HEAD
cargo build --release --locked --no-default-features -p mochid
```

Then put `target/release/mochid` in place of the installed one and restart it. A Mochi update brings the official one back.

The plugin itself needs Mochi 0.5.0 or newer. The last version for Mochi 0.4.8 is commit `f4389b7`.

On a Mochi without the action, the card and `mochi ipc gamma status` say "This Mochi's night light has no screen action", and the levels stay saved but unapplied.

The compositor gives each screen's gamma to one program. Turn off other gamma programs, like wlsunset, gammastep or hyprsunset. On Hyprland, a program refused a screen's gamma blocks that screen for every program until Hyprland restarts, so this plugin never asks for the gamma itself.

## Installation

Clone into your Mochi plugins directory:

```sh
git clone https://github.com/Xonex5/mochi-luminosity.git ~/.config/mochi/plugins/gamma
```

In `~/.config/mochi/plugins.toml`:

```toml
[plugins.gamma]
source = "path:plugins/gamma"
```

In `~/.config/mochi/config.toml`, add `"gamma"` to `modules`:

```toml
modules = [
    # ...
    "nightlight",
    "gamma",
]
```

Then build and load it:

```sh
mochi plugins install gamma
```

## Actions

The screen is an output like `DP-2`, `focused` (the default) or `all`.

```sh
mochi ipc gamma luminosity 80 DP-2     # 80%, or +10, -10
mochi ipc gamma gamma 1.2 HDMI-A-1     # 1.2, or +0.1, -0.1; 1 is normal
mochi ipc gamma up                     # the focused screen, by `step`
mochi ipc gamma down all
mochi ipc gamma reset DP-2
mochi ipc gamma status
```

On Hyprland:

```ini
bind = SUPER, F2, exec, mochi ipc gamma down
bind = SUPER, F3, exec, mochi ipc gamma up
```

## Settings

```toml
[module.gamma]
# How much `up` and `down` change a screen's luminosity, in percent.
# step = 5
# The lowest luminosity a screen can go to, in percent, so it never goes black.
# min_luminosity = 20
```

## Editing the card

An installed Mochi reads each view once. After changing `views/`, run `systemctl --user restart mochid` to see the change.
