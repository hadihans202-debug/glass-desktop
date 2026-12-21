<p align="center"><img src="assets/logo.svg" width="112" alt="Glass desktop"></p>

# Glass V2 for Windows 11

Glass brings a Dock, menu bar, widgets and live activities to Windows 11. ModePicker is its companion for switching power plans on supported ASUS laptops running G-Helper. V2 is a native Rust rewrite. The [original C# version and its setup guide](README-V1.md) are still available.

**[Download the Windows x64 installer](https://github.com/hadihans202-debug/glass-desktop/releases/download/v2.0.1-rc.2/GlassV2-2.0.1-rc.2-win-x64.zip)** · [Release notes and checksum](https://github.com/hadihans202-debug/glass-desktop/releases/tag/v2.0.1-rc.2) · [V2 source](GlassV2)

> **First public preview · 2.0.1-rc.2**  
> The installer is an unsigned ZIP with a PowerShell setup script. Save your work and close games before switching desktop versions. Avoid switching during calls or screen sharing.

## Explore V2

| Surface | What you can do |
| --- | --- |
| Dock and window previews | Magnify app icons, preview open windows and close a window from its preview. |
| Menu bar and Control Center | Open the calendar from the date, notifications from the time, and adjust sound, brightness and glass tint. |
| Live activities | Expand the music player for playback, lyrics and optional Spotify controls. Follow calls, timers and charging from the menu bar. |
| Apps, Spotlight and Games | Find apps and files, preview a result with Quick Look and inspect game launch details. |
| Desktop widgets | Keep files, weather, reminders, calendar and playback controls on the desktop. |
| ModePicker | Switch plans from the icon strip and check battery health, charge limits and device status. Available controls depend on your hardware. |

## Install

Use **Windows 11 x64** and **64-bit PowerShell 7**. You need administrator approval for installation. The prebuilt package includes Glass and ModePicker. It does not require Rust.

1. Download the installer ZIP above. GitHub’s automatic source archives do not contain the installer.
2. From the download folder, run the following command and compare the result with the SHA-256 value on the release page. Stop if it differs.

   ```powershell
   Get-FileHash .\GlassV2-2.0.1-rc.2-win-x64.zip -Algorithm SHA256
   ```

3. Extract the entire ZIP into a fresh folder. Keep the checksum file outside it. Open PowerShell 7 **as Administrator** in the folder containing `Setup.ps1`.
4. Run `.\Setup.ps1` to install. For the optional hardware helper on a supported ASUS laptop, run `.\Setup.ps1 -Helper` instead on first install.
5. **Activate V2** with one command from the table. Activation starts V2 and enables it at sign-in.

| Your setup | Run after installation |
| --- | --- |
| No previous Glass installation | `.\install\switch-to-v2.ps1 -WithoutV1` |
| Switching from V1 | `.\install\switch-to-v2.ps1` and follow the prompt to quit V1 from the tray |

Keep the extracted folder for maintenance. The root-level `Install.ps1` belongs to V1.

## Update or undo

Run these commands from the extracted installer folder in elevated PowerShell 7.

| Goal | Command |
| --- | --- |
| Update an active V2 installation | `.\Setup.ps1 -Update` from the new package. This restarts Glass. |
| Restore the previous V2 binaries after an update | `.\install\update-v2.ps1 -Rollback` |
| Undo V2 activation | `.\install\rollback-to-v1.ps1` restores the previous startup state. Only an existing V1 installation can be restored. |
| Remove V2 | Undo activation first, then run `.\install\uninstall-v2.ps1`. User data is retained. |

## Personalization and privacy

- Liquid Glass can sample the background behind supported panels when local sampling is enabled. Leave sampling off if you prefer to avoid reading background pixels.
- For Velvet, supply your own artwork at `%LOCALAPPDATA%\GlassV2\Settings\Velvet.jpg`.
- Spotify account features require your own developer app and authorization. Keep credentials, logs and personal screenshots out of public issues.

## Known limits

Frame delivery can vary on high-refresh displays. ModePicker reached 8.37 ms per frame in testing, but some runs were closer to 16.74 ms. The 90 MB idle and 150 MB active targets have not been verified across all processes. Hardware-specific controls have limited coverage outside the test laptop.

## Build the public V2 apps

Use a recent stable Rust toolchain with the x64 MSVC target, Visual Studio C++ Build Tools and the Windows SDK including `fxc.exe`. From the repository root, run

```powershell
Set-Location GlassV2
cargo build --locked --release --bin GlassV2 --bin ModePickerV2
```

The executables are in `GlassV2\target\release`. Building does not activate the desktop. The [installer scripts](GlassV2/install) handle activation and rollback.

## License

[MIT](LICENSE). This independent project is unaffiliated with Apple, ASUS or G-Helper.

