# WireView Taskbar

Shows the per-wire current of a Thermal Grizzly WireView Pro II on the Windows 11 taskbar.

## Install

Download `WireViewTaskbar-Setup.exe` from the latest release and run it. It installs for your user
only (no administrator rights) and starts the widget just left of the clock.

Hover over the widget for all values. Right-click it for the settings: style, the second line (power,
connector temperature or one of the two external temperature sensors), color, text weight,
theme (System, Light or Dark), which display's taskbar, the alarm notification,
starting with Windows and updates. Red means the WireView reports a current imbalance. Grey means it
can't be read right now. Double-click the widget to open the WireView app.

The widget updates itself from this repository's releases. Remove it in Settings > Apps.

## Build

```
cargo build --release
```

This gives `target\release\WireViewTaskbar.exe`. The same file is the setup: named
`WireViewTaskbar-Setup.exe` it installs itself. The icon and manifest need `rc.exe` and `cvtres.exe`
from the Windows SDK and Visual Studio Build Tools; without them it builds without both.

## Release

1. Raise `version` in `Cargo.toml` and build.
2. Copy `target\release\WireViewTaskbar.exe` to `WireViewTaskbar-Setup.exe`.
3. Publish a GitHub release tagged `v<version>` with that file attached.
