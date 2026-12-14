# WireView Taskbar

Shows the per-wire current of a Thermal Grizzly WireView Pro II on the Windows 11 taskbar.

Plug in the WireView over USB and run `WireViewTaskbar.exe`. Right-click the widget to change the
style, color and text weight, or to start it with Windows. Hover over it for all values.

Red means the WireView reports a current imbalance. Grey means it can't be read right now.

## Build

```
cargo build --release
```

The program is `target\release\WireViewTaskbar.exe`, a single file with nothing to install.
