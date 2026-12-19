<p align="center">
  <img src="docs/images/logo.png" width="96" alt="WireView Taskbar logo">
</p>

<h1 align="center">WireView Taskbar</h1>

<p align="center">
  The current on every 12V-2x6 wire, right on your Windows 11 taskbar.<br>
  A small, native widget for the Thermal Grizzly WireView Pro II.
</p>

<p align="center">
  <a href="https://github.com/EliasKortlang/wireview-taskbar/releases/latest"><img src="https://img.shields.io/github/v/release/EliasKortlang/wireview-taskbar?label=download" alt="Latest release"></a>
  <a href="https://github.com/EliasKortlang/wireview-taskbar/actions/workflows/build.yml"><img src="https://github.com/EliasKortlang/wireview-taskbar/actions/workflows/build.yml/badge.svg?branch=develop" alt="Build"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/Windows-11-0078D4" alt="Windows 11">
</p>

<p align="center">
  <img src="docs/images/styles.png" alt="The six widget styles on the taskbar">
</p>

## Features ✨

- **Lives on the taskbar**, just left of the clock, and hides with it when you go fullscreen.
- **Six styles**: bars with the highest wire, numbers for all six wires, stacked meters, bars with
  power, a graph of the last minute, or just a status dot.
- **Second line** of your choice: power, connector temperature or one of the two external sensors.
- **Hover for everything**: the current and voltage of each wire, the total power and the
  temperatures, with an optional blurred background.
- **Warns you**: the widget turns your warning color when the WireView reports a current imbalance,
  and an alarm notification, with the sound you choose, shows even while you game.
- **In the system tray** too, under "Show hidden icons": click it for the settings. Can be turned off.
- **Your colors**: pick any color for the widget and for the warning, or your Windows accent color.
- **Feels like Windows 11**: Fluent icons, Mica, light, dark and contrast themes, full keyboard control of the settings, 14 languages.
- **Light**: one small Rust program, no runtime, a few MB of memory.
- **Installs per user** without administrator rights and updates itself.

<p align="center">
  <img src="docs/images/hover.png" alt="The hover box with all values">
</p>

## Settings

Right-click the widget and choose Settings. Click the widget to see all values, or turn on "Open with a
double-click" to open the WireView app from it.

<p align="center">
  <img src="docs/images/settings.png" width="720" alt="Settings: style, second line and color">
</p>

<p align="center">
  <img src="docs/images/settings-colors.png" width="720" alt="Settings: warning color, text weight, theme and blur">
</p>

| Color | Meaning |
| --- | --- |
| Your color | The current is spread evenly over the six 12 V wires. |
| Warning color | Some wires carry much more current than others: the WireView's own alarm. |
| Grey | The WireView isn't connected, or another app is using it. |

## Install

Download **`WireViewTaskbar-Setup.exe`** from the
[latest release](https://github.com/EliasKortlang/wireview-taskbar/releases/latest) and run it. It installs for your user
only and starts the widget right away. Remove it in Settings > Apps > Installed apps.

## Build

```
cargo build --release
```

This gives `target\release\WireViewTaskbar.exe`. The same file is the setup: named
`WireViewTaskbar-Setup.exe` it installs itself. The icon and manifest need `rc.exe` and `cvtres.exe`
from the Windows SDK and Visual Studio Build Tools; without them it builds without both.

## Release

Work happens on `develop`; `main` only gets what is released.

1. On `develop`, raise `version` in `Cargo.toml`.
2. Merge `develop` into `main` and push.
3. Tag `main` with that version and push the tag: `git tag v1.1.0` and `git push origin v1.1.0`.

GitHub then builds `WireViewTaskbar-Setup.exe` and publishes it as the release. Installed copies
update themselves from it.

## License

[MIT](LICENSE). WireView Taskbar is an independent project, not made or endorsed by Thermal Grizzly.
WireView is a trademark of Thermal Grizzly.
