# Glass V2 (Rust): the plan

Owner decision (2026-12-15): rewrite Glass in Rust as **V2**, built slowly in the background. **V1 (today's C# Glass)
stays the live desktop the whole time.** No V1 file is overwritten. When V2 matches V1 and passes its checks, the owner
switches over, and can switch back.

Read this first if you are Codex or Claude working on V2. AGENTS.md rules still apply (claims, backups, log, privacy).

---

## 1. Ground rules (never break these)

| Rule | Detail |
|---|---|
| V1 is untouched | Nothing in `Glass/`, `ModePicker.cs`, the install folder `C:\Program Files\G14 Tools\ModePicker\` or the "Glass Desktop" task is changed for V2. |
| V2 lives in its own folder | `GlassV2/` in this repo (Cargo workspace). Build output in `GlassV2/target/` (git-ignored). |
| V2 has its own everything | Exe `GlassV2.exe`, install folder `C:\Program Files\G14 Tools\GlassV2\`, settings `glass-v2-settings.txt`, logs, cache, scheduled task "Glass V2" (created **disabled**). |
| V2 reads V1, never writes it | First run imports a **copy** of V1's `glass-settings.txt`. Same key names where the meaning is the same, so the owner's choices carry over at switch-over. |
| Preview mode while V1 is live | Until switch-over, V2 runs with `--preview`: no work-area reservation, no global hotkeys (F6 etc.), no tray icon, no window hooks that change other apps. It only draws and reads. So both can run at once without fighting. |
| No on-screen tests without the owner's OK | Same rule as V1. V2's picture checks render off-screen (see 5). |
| Privacy | Same as V1: logs and checks never contain notification text, titles, song names, paths, Wi-Fi names or keys. FRIDAY code stays private (`GlassV2/private/`, git-ignored). Don't copy AGPL/GPL code (Seelen UI, ShareX). |
| V1 policy during the rewrite (recommended, owner to confirm) | V1 gets bug fixes and the Codex must-fix batch only. New features go on V2's list (section 7) so nothing is built twice. If the owner wants a feature in V1 now, add it to V2's parity list at the same time. |

---

## 2. The stack

- **Rust** (1.100 installed) with **`windows-rs`** (Microsoft's official Rust bindings for all Windows APIs).
- **Drawing and animation:** `Windows.UI.Composition` (the engine Windows itself uses), hosted in normal Win32 windows.
  Animations (springs, easing) run inside Windows' compositor, not on our thread, so a busy app never stutters them.
- **Real blur:** compositor backdrop brush (live blur of what's behind), plus the DWM backdrop call on each window.
- **Text:** DirectWrite (Windows' text engine) drawn into compositor surfaces with Direct2D.
- **Off-screen pictures for checks:** `Windows.Graphics.Capture` from a compositor visual: no pop-up windows.
- **Data:** `winsqlite3.dll` (built into Windows, as V1), JSON with `serde_json`, HTTP with `ureq` or WinHTTP.
- **Rule for crates (libraries):** only well-known, permissive licence (MIT/Apache/BSD), and only when it saves real work.

### Workspace layout

```
GlassV2/
  Cargo.toml              workspace
  crates/
    glass-ui/             our small UI kit (see 3): windows, visuals, layout, text, input, scrolling, animation, blur
    glass-sys/            Windows wrappers: appbar/work area, hooks, DWM thumbnails, power, battery, audio COM,
                          WinRT media/notifications/Bluetooth/Wi-Fi/radios, Credential Manager, sqlite, ASUS ACPI
    glass-core/           settings (same key=value format as V1), log, single instance, updater/rollback, perf probe
    menubar/  dock/  island/  control-center/  notify/  spotlight/  widgets/
    launchpad/  mission-control/  games/  settings-window/  hud/  desktop/
    glass/                the GlassV2.exe binary: wires the features together
  specs/                  one behaviour spec per V1 area (the contract V2 must match)
  private/                FRIDAY (git-ignored)
  deploy/                 build + install scripts (personal paths stay in deploy-local/, git-ignored)
```

---

## 3. glass-ui: build only what V1's screens need

This is the hardest and most important part. Claude (Opus) owns it. Its API is frozen after Phase 1, then changes only
by a short claim plus a line in the **API log** at the end of this file.

| Piece | First version | Later |
|---|---|---|
| Windows | Bar, popup, panel, overlay kinds; layered tool window, always on top, DPI aware | Per-monitor moves |
| Visual tree | Rect (corner radius, fill, border), image, text, backdrop blur, shadow, clip | Shader effects |
| Layout | Row, column, stack, grid; padding, gap, centre; measured once, not per frame | – |
| Animation | Compositor springs and easing for position, opacity, scale, size, colour; "animate size smoothly" (FLIP) helper | Keyframe sequences, stagger |
| Input | Mouse, hover, click, right-click, keyboard focus, wheel | Touchpad gestures |
| Scrolling | Inertia scrolling done by the compositor (`InteractionTracker`) | – |
| Text box | Typing, caret, select, copy/paste | IME (TSF) for other languages: by Phase 6 (Spotlight) |
| Accessibility | Names and roles for screen readers (UI Automation): basic | Full |

---

## 4. Phases

Each phase ends at a **gate**: its checks pass, the owner sees pictures, and the numbers meet the budget (section 5).
Usage figures are Claude's weekly-limit share, **estimates**; Codex's share is extra and comes off Claude's.

Owner (2026-12-15): **give Codex as much as possible.** Owner (2026-12-17): **GPT Astra builds the framework
(Phase 0)**, with `GLASS-V2-HANDOFF.md` as its brief, and **all work is one step at a time**: one agent, one step,
report, wait for the owner's go. No parallel work. The "Who" column says who does each phase, not that they overlap.

| # | Phase | Who | Claude usage (est.) | Gate |
|---|---|---|---|---|
| 0 | **Foundation (framework):** workspace skeleton, spikes, glass-core, glass-ui (window, visuals, layout, text, animation, blur, input, scrolling, text box), checks, build script. Steps 0.1–0.12 in `GLASS-V2-HANDOFF.md`. | **GPT Astra**; Claude reviews | 0.05 (review) | A test window: blur, text, springs, scroll list, under 25 MB RAM; `cargo test` and `--check` pass |
| 1 | **Menu bar pilot:** the approved mock, all mix-and-match options, clock, status icons, battery icon, song pill (preview mode). Status readers (battery, Wi-Fi, Bluetooth, sound, media) come from Codex's glass-sys. | Claude Opus + **Codex** (readers) | 0.1–0.15 | Side-by-side with V1: RAM, frame times, look. **Owner go / no-go on continuing in Rust.** |
| 2 | **Control Center** + status menus (toggles, sliders, Wi-Fi/Bluetooth/battery/sound menus) | Claude Opus (screens) + **Codex** (all the Windows calls behind them) | 0.2–0.35 | Owner picture review; sliders and toggles at 60 fps |
| 3 | **Island / Now Bar + live activities** (song pill states, card, album colours, timers, calls, glow/tint). Lyrics engine is Codex's. | Claude Opus + **Codex** (lyrics, media) | 0.2–0.35 | Matches `LIVE-ACTIVITIES.md`; equaliser live |
| 4 | **Dock** + window tracking (minimise, close, tray apps, magnify, stacks) | **Codex** (Claude reviews smoothness) | 0.05 (review) | Close/minimise works on Discord, Slack, Spotify, plain apps |
| 5 | **Notifications + Notification Center + widgets** | **Codex** | 0.05 (review) | No real text in checks; banners, history, reminders |
| 6 | **Spotlight** (search, answers, offline currency, IME) + **Launchpad** + **Mission Control** (DWM thumbnails) | **Codex** | 0.1 (review) | Smooth scroll with 200+ apps; typing in other languages works |
| 7 | **Games**, **Settings window** (sidebar with coloured icons), HUDs, desktop menu, hot corners, screenshots (F6), the rest | **Codex** | 0.05 (review) | Parity list for each screen ticked |
| 8 | **FRIDAY** (private): first keep V1's FRIDAY running as its own process and talk to it; port later only if worth it | Claude Opus | 0.1–0.2 | Wake word, island, no speaker false-wakes |
| 9 | **ModePicker V2** (Rust tray app: modes, ASUS ACPI, GPU mode, charge limit, stats, Gemini planner) | **Codex** | 0.05 (review) | Same power mode before and after every action |
| 10 | **Switch-over:** full parity list, 24-hour memory soak, game test, then the owner flips the tasks. V1 stays installed for 2 weeks for rollback. | Claude Opus | 0.1 | Owner's OK |

**Total Claude (est.):** about 1–1.6 weekly limits, with GPT Astra on Phase 0 and Codex on most screens.
**Order, strictly one step at a time:** 0 → 1 (decision point) → 2 → 3 → 4 → 5 → 6 → 7 → 9 → 8 → 10. Codex's
"start now" items in 6b become steps inside the phase that first needs them (e.g. the menu bar spec and status
readers just before Phase 1). Each step ends with a report and the owner's go.

---

## 5. Checks and budgets (every phase)

| Check | How | Budget |
|---|---|---|
| Logic | `cargo test` in each crate (settings parser, lyric timing, game scanners, encoders) | All pass |
| Self-check | `GlassV2.exe --check` writes `v2-check.txt`: layout fits, nothing clipped, padding even (V1's MenuCheck idea). Never real text. | PASS |
| Pictures | `GlassV2.exe --pictures <dir>` renders each screen off-screen to PNG (no pop-ups) for owner review | Owner OK |
| Performance | `GlassV2.exe --perf` logs RAM, GPU memory, CPU, frame times for 2 minutes of scripted animations | Whole app idle **≤ 60 MB RAM**, menu bar alone ≤ 25 MB, idle CPU ≈ 0, frames ≤ 16 ms, no growth over 24 h |
| Games | Fullscreen and borderless games (incl. bottom-flush windows): bar hides, animations pause, graphics memory released **without restarting** | Pass |
| Review | Every phase gets a ponytail review (Opus) before its gate; Codex's code is reviewed by Claude and Claude's big pieces may be reviewed by Codex | Must-fix items done |

### 5b. Motion quality bar: as smooth as a Mac or an iPhone (owner, 2026-12-17)

No jitter, no stutter, no hitch, no flash, no snap. Every screen's gate includes these; a screen that misses one is not
done, however good it looks in a picture.

| # | Rule | How it is checked |
|---|---|---|
| M1 | **Every frame on time** at the display's real refresh rate (60, 120, 165 Hz), not a fixed 60 | `--perf` reads DWM frame timing: **0 dropped frames** in the 2-minute animation script; 99th-percentile frame time ≤ one refresh interval |
| M2 | **Smooth under load**: same result with the CPU at 100 % (a stress run), on battery, in Eco GPU mode, at 100/125/150 % scaling | `--perf --stress`; ≤ 1 % dropped frames, none in a row |
| M3 | **Animations run in Windows' compositor**, never stepped by our code each frame | Code review: no per-frame timers or property sets during animations |
| M4 | **Interruptible, like iOS**: a new target mid-animation continues from the current on-screen position and speed; never jumps back or restarts | Scripted test: retarget at 25 / 50 / 75 % and compare positions frame to frame |
| M5 | **Springs, not fixed curves**, from one shared set of motion presets (e.g. default, snappy, bouncy, gentle), so everything feels like one system | Presets live in glass-ui only; screens never invent their own timings |
| M6 | **Follows the finger**: scroll and drag move 1:1 with the touchpad, with momentum and soft rubber-band edges | Owner test on the touchpad |
| M7 | **No first-time hitch**: menus, Control Center and the island are as smooth on the first open as on the tenth (surfaces, images and text prepared before the animation starts) | `--perf` measures the first open separately |
| M8 | **No layout or text redraw during an animation**: content moves as finished layers; text is re-drawn crisp only when it stops | Code review + `--perf` |
| M9 | **Sharp at rest**: final positions land on whole device pixels; text never ends blurry after a scale | Pictures at 100 / 125 / 150 % |
| M10 | **Window size never animated frame by frame**: windows are created at their largest size and the content is clipped and scaled inside (the FLIP way) | Code review |
| M11 | **Instant response**: hover and click feedback starts on the next frame | `--perf` input-to-frame time ≤ 1 refresh interval |
| M12 | **Reduce motion respected**: Windows' "Animation effects" off and the owner's per-animation toggles swap movement for quick fades | `--check` with the setting on |

**All known V1 issues fixed:** before Phase 1, one step collects every problem the owner reported on V1 (WORKLOG,
notes, screenshots) into `GlassV2/specs/known-issues.md`. Each item becomes a test in the phase that owns it, and its
gate can't pass while one is open.

---

## 6. Who does what, and how we avoid clashes

| Worker | Takes |
|---|---|
| Claude Opus | Workspace skeleton, **glass-ui**, off-screen picture check, menu bar pilot, Control Center screens, island screens, FRIDAY, reviews of every Codex crate, installs, switch-over |
| Claude Sonnet | Only small helper jobs for Claude (spot reads, parity ticks). Opus spot-checks. |
| Codex | **Everything else** (queue below): specs, glass-core, glass-sys, all logic crates, and after the Phase 1 gate the Dock, notifications, widgets, Spotlight, Launchpad, Mission Control, Games, Settings window, HUDs, desktop pieces and ModePicker V2. Works only inside the folders it has claimed. |

### 6b. Codex's queue (in order; take the next item, claim its folder, log it when done)

**No drawing needed** (done one at a time, when the owner gives the go; GPT Astra's Phase 0 comes first). The workspace `GlassV2/Cargo.toml` uses
`members = ["crates/*"]`, so a new crate needs no edit to it. If it doesn't exist yet, whoever starts first creates it.
1. **Specs** `GlassV2/specs/<area>.md` for every V1 area: what it does, settings keys and values, sizes, colours,
   timings, edge cases and bugs we already fixed (read V1 code, `LIVE-ACTIVITIES.md`, `CODEX-NEXT.md`, WORKLOG). Claude
   reads the menu bar, Control Center and island specs before Phase 1, so write those three first.
2. **Admin list** `specs/admin.md`: every V1 action that needs admin rights, and which can run as a normal user.
3. **glass-core**: settings (same `key=value` format; list values use V1's `Encode`: rows joined by `|`, fields by `,`,
   each field URL-escaped), first-run import of a copy of V1's settings, log (never personal text), single instance,
   perf probe (RAM, GPU memory, CPU, frame times). With `cargo test`.
4. **glass-sys** (Windows calls, no UI), each with a small test or self-check: battery and power, Wi-Fi, Bluetooth,
   radios, audio (volume, output device, per-app), brightness, media sessions (now playing, album art, controls),
   notification listener, appbar and work area, window list and events (for the Dock), DWM thumbnails, Credential
   Manager, sqlite, ASUS ACPI.
5. **Logic crates:** lyrics (sources, LRC parsing, timing, the owner's own script/source, sync to the song), games
   library (Steam, Epic, manual list, SteamGridDB covers), Spotlight answers (calculator, units, offline currency),
   Gemini client with the privacy scrub (never send keys, tokens, passwords, emails, serials, product keys, BitLocker
   keys, MAC/IP, Wi-Fi names, account name).

**After the Phase 1 gate** (glass-ui frozen; build screens only with glass-ui, ask Claude for missing pieces via the
API log): 6. Dock → 7. Notifications + NC + widgets → 8. Spotlight → 9. Launchpad → 10. Mission Control → 11. Games →
12. Settings window → 13. HUDs, desktop menu, stacks, hot corners, screenshots → 14. ModePicker V2.

**Codex done-rule for every item:** builds with `cargo build --release`, `cargo test` passes, `--check` passes for
screens, no personal text in logs or checks, WORKLOG entry starting `V2:`, then ask Claude (via the owner) for review.

- **One owner per crate at a time:** claim the crate folder in WORKLOG (e.g. `GlassV2/crates/games/`).
- **Hot spots:** `glass-ui/`, `glass-sys/`, `glass-core/`, workspace `Cargo.toml`, `glass/` binary. Claim briefly; note any
  API change in the API log below so others update their crates.
- **Specs first:** before porting an area, its spec exists in `GlassV2/specs/` (what V1 does, settings keys, sizes,
  colours, timings, edge cases learned the hard way). The spec is the contract; V1 code is the reference, not to be
  translated line by line.
- **Git:** V2 is committed to `main` inside `GlassV2/` only (no branch switching in the shared folder). Commit at each
  gate, push only when the owner asks, check diffs for personal details as usual.
- **Log:** WORKLOG entries start with `V2:` so V1 and V2 work are easy to tell apart.

---

## 7. Lists

### V2 parity list (filled per phase from the specs; switch-over needs all ticked)
- [ ] Menu bar  - [ ] Status menus  - [ ] Control Center  - [ ] Dock  - [ ] Island / live activities  - [ ] Lyrics
- [ ] Notifications + NC  - [ ] Widgets  - [ ] Spotlight  - [ ] Launchpad  - [ ] Mission Control  - [ ] Games
- [ ] Settings window  - [ ] HUDs  - [ ] Desktop menu / stacks / hot corners  - [ ] Screenshots (F6)  - [ ] FRIDAY
- [ ] ModePicker  - [ ] Updater + rollback  - [ ] Game mode

### New features parked for V2 (not built in V1)
- (add here)

### Open decisions for the owner
1. Confirm the V1 policy: bug fixes only while V2 is built?
2. ModePicker: separate Rust tray app (plan above) or merged into Glass V2?
3. FRIDAY: keep the C# FRIDAY as its own process (cheap) or port to Rust later?

---

## API log (glass-ui / glass-sys / glass-core changes after the Phase 1 freeze)
| Date | Agent | Change | Crates to update |
|---|---|---|---|
