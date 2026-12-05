# START HERE (for any AI or person picking this up)

The owner's ASUS ROG Zephyrus G14 (2024, GA403UI) runs two home-made Windows apps on top of G-Helper:
**ModePicker** (power modes, alerts, glass control panel) and **Glass** (a macOS 27 "Golden Gate"-style desktop:
menu bar, dock, Spotlight, Apps grid, widgets, Control Center, notifications, Now Bar, Mission Control, Games view).
Both are C# (.NET Framework 4, compiled with the `csc.exe` that ships with Windows; no SDK needed).

## Read in this order
0. If you are an AI agent: `AGENTS.md` (how Codex and Claude share this folder) and `WORKLOG.md` (who is editing what).
1. This file.
2. `HANDOFF.md` (local only, not in the public repo) sections 1 (the owner's rules), 2 (laptop facts), 3 (G-Helper setup). Older sections are history.
3. `GLASS-PLAN.md` (local only, not in the public repo): the Glass project log. It is a log, not a spec: **sections are not in date order**; read the
   "Where things run now" block (search for `MOVED to Program Files`) and the newest dated sections (12-04) first,
   then "Researched limits" and "Safety rules for the build" at the end.

## Where things are (12-04)
| What | Path |
|---|---|
| Running apps (admin, read-only for normal users) | `C:\Program Files\G14 Tools\ModePicker\ModePicker.exe`, `...\ModePicker\Glass\Glass.exe` |
| Their settings, state, logs | same folders (`glass-settings.txt`, `state.txt`, `battery-stats.txt`, `glass-errors.log`, `errors.log`) |
| Source + build scripts | `%USERPROFILE%\Downloads\GHelper\ModePicker\` (`ModePicker.cs`, `Build.ps1`; `Glass\src\*.cs`, `Glass\Build-Glass.ps1`) |
| Old exes in Downloads | NOT used anymore (left in place; delete only what the owner names) |
| Source backups before each round | `glass-backup\src-before-*`, `ModePicker.before-*.cs` |
| Start at sign-in | Task Scheduler: "Glass Desktop" and "GHelper Mode Picker" (Highest) |
| G-Helper | `%USERPROFILE%\Downloads\GHelper\GHelper.exe` (third party, its own updater), config `%APPDATA%\GHelper\config.json` |
| Mac cursors | scheme "macOS" = `Downloads\GHelper\cursors-macOS-94` + Windows cursor size 48 (`cursors-macOS*` others are unused tests) |
| Phase 1 setting backups | `glass-backup\` (registry exports, Nilesoft theme, Wallpaper Engine config) |

## Build and deploy
Build to a temp exe: `Glass\Build-Glass.ps1 -Out <temp>\Glass.exe` or `Build.ps1 -Out <temp>\ModePicker.exe`.
Deploy needs an admin shell (Program Files):
- **Glass, silently (preferred, the owner hates visible restarts):** copy to `...\Glass\Glass.next.exe`; Glass swaps it in
  by itself while the screen is locked or the owner has been idle 10+ minutes, never during a game.
- **Glass, now:** set `quit=1` in `...\Glass\glass-settings.txt`, `Stop-ScheduledTask 'Glass Desktop'`, copy over
  `Glass.exe` (old one to `Glass.previous.exe`), `Start-ScheduledTask 'Glass Desktop'`.
- **ModePicker:** stop task "GHelper Mode Picker" + process, copy, start task.

## Checks before any deploy
- `Glass.exe --shot <dir>` (stop live Glass first for a real result) must write `clicks.txt` = `CLICK CHECK PASSED`.
  An early version blocked every mouse click on the desktop; this check exists so it never happens again.
  **Tell the owner before running it**: it pops windows on screen.
- No game running; G-Helper `performance_mode` in `config.json` must be the same before and after.
- RAM budget: Glass under 100-110 MB private working set (Task Manager "Memory").

## The owner's rules (short; details in HANDOFF.md section 1)
- Confirm before adding or changing anything; offer choices as a short menu; build exactly what was picked.
- Never touch the power mode, show popups or restart anything while a game is running.
- Delete only what the owner names; use the Recycle Bin.
- No visible restarts of Glass if avoidable; no crashes, no lag; low RAM and battery use.
- Never inject into games (anti-cheat bans); only work with genuine, signed third-party software.
- Casual, short messages; plain answers, tables welcome.
