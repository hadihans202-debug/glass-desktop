<p align="center">
  <img src="assets/logo.svg" width="140" alt="Glass desktop logo">
</p>

<h1 align="center">Glass desktop</h1>

<p align="center">
  A macOS 27 "Golden Gate"-style <b>Liquid Glass</b> desktop for Windows 11, plus <b>ModePicker</b>,
  a power-mode companion for ASUS laptops running G-Helper.
</p>

---

Two small native Windows apps written in C# (.NET Framework 4, built with the compiler that ships with Windows,
no SDK, no third-party dependencies). Built for and tuned on an ASUS ROG Zephyrus G14 (2024, GA403UI), but Glass runs
on any Windows 11 PC.

## Glass

A Mac-style desktop shell drawn in real Liquid Glass: a pixel shader (rounded-box SDF, compiled at start with Windows'
own `d3dcompiler_47`) bends the light along each glass rim, adds a directional highlight and a soft shadow, over a live
capture of what is really behind the window.

- **Menu bar** with the front app's name, the system tray icons, overflow for crowded icons, a clock and a month menu
- **Control Center**: Wi-Fi, Bluetooth (pair and connect), sound with per-app volume, brightness, Focus modes, Night Shift
  and more, plus a clear-to-tinted glass slider
- **Now Bar**: a Samsung-style live capsule in the menu bar for the song playing (synced lyrics, visualizer), timers and
  charging, which morphs into a full card when clicked
- **Notifications**: glass banners and a Notification Center grouped by app
- **Dock**: magnification, launch bounce, attention bounce, unread badges, live window previews, separate icons per Chrome
  profile, a Downloads stack, drop a file on an app to open it with that app, Trash, minimize-into-dock animation, auto-hide
- **Spotlight** (Alt+Space): apps, files (Windows Search index), math and unit conversion, clipboard history, quick
  commands; press Space to preview a file
- **Apps grid** (Alt+F1), **Mission Control** (Ctrl+Up) and a **Games** view for Steam, Epic and Xbox games
- **Widgets** you can add and remove: clock, calendar, weather (feels-like, air quality, UV, sunrise/sunset),
  batteries (laptop + Bluetooth devices), now playing, reminders, system stats, screen time, world clock, photos
- **Volume and brightness HUD**, **Live Text** (copy text from any part of the screen with Windows' on-device OCR),
  privacy dots for mic/camera use, auto light/dark
- **Silent updates**: a new build waits and swaps itself in only while the screen is locked or the user is away

## ModePicker

A tray companion for [G-Helper](https://github.com/seerge/g-helper): pick a power mode when the charger is plugged in
or removed, low-battery / weak-charger / heat / memory alerts, an app-on-the-big-GPU watcher, battery calibration and
trip charge, quick fixes (audio, Wi-Fi), notes and text snippets, and a glass control panel.

## Build from source

```powershell
# Glass
powershell -ExecutionPolicy RemoteSigned -File Glass\Build-Glass.ps1 -Out $env:TEMP\Glass.exe
# ModePicker
powershell -ExecutionPolicy RemoteSigned -File Build.ps1 -Out $env:TEMP\ModePicker.exe
```

Requirements: Windows 11 (64-bit) with .NET Framework 4.8 (built in). ModePicker needs G-Helper and an ASUS laptop.

The two build commands produce executables in your temp directory. Start with the Glass build if you only want to evaluate the desktop shell. ModePicker is a separate app for G-Helper and compatible ASUS hardware. A source build does not register a login task.

Before configuring launch at sign-in, review [the Windows permissions and compatibility notes](#deployment) and [the privacy information](PRIVACY.md).

## Testing

`Glass.exe --shot <folder>` opens every window, saves screenshots and writes `clicks.txt`: a self-check that the clear
parts of the screen still pass clicks through to other apps. It must say `CLICK CHECK PASSED` before a build is deployed.

## Deployment

- Glass is supplied as source. Build it and run the click check above before using it as part of your desktop setup.
- `Install.ps1` registers and starts a highest-privilege **ModePicker** login task from an existing Program Files installation. It does not copy the executable or set up Glass.
- `Uninstall.ps1` removes the ModePicker startup task. The [maintainer setup notes](START-HERE.md) describe the original laptop configuration.

## Status

A personal project, shaped around one laptop and one person's preferences. It works daily on that machine, but it is
not packaged for general use: read the code before running it, and use it at your own risk.

Not affiliated with Apple, ASUS or the G-Helper project. No Apple artwork, icons, fonts or sounds are included.

## License

[MIT](LICENSE): use, change and share it freely; keep the copyright notice.
