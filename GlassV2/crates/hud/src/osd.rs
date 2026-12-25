//! Key-press feedback over a game, G-Helper's way: a small layered window that never
//! activates, takes no clicks and sits on top. Each press draws one bitmap with GDI and hands
//! it to UpdateLayeredWindow (no blur, no backdrop, no DirectComposition); the picture is
//! kept, so a repeated key with the same value redraws nothing. After that only its alpha
//! changes, paced on DWM's composition clock, while it fades out. It is raised only when it
//! first shows, and the foreground window is never touched.
use crate::logic::{self, Kind, Level};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::SystemInformation::GetTickCount,
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, Result, w},
};

/// DIP size and distance from the top of the game's screen (the HUD pill's place).
const W: f32 = 236.;
const H: f32 = 52.;
const TOP: f32 = 32.;
pub const STYLE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(
    WS_EX_TOPMOST.0
        | WS_EX_TOOLWINDOW.0
        | WS_EX_LAYERED.0
        | WS_EX_NOACTIVATE.0
        | WS_EX_TRANSPARENT.0,
);

/// Windows says an exclusive D3D fullscreen game holds the screen.
pub fn exclusive() -> bool {
    // SAFETY: a plain state query.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}
/// Time since the last real keyboard or mouse input (any app); MAX when unknown.
pub fn since_input() -> Duration {
    glass_ui::diagnostics::last_input().map_or(Duration::MAX, |last| {
        // SAFETY: a plain tick read.
        Duration::from_millis(unsafe { GetTickCount() }.wrapping_sub(last).into())
    })
}

/// One drawn feedback: a premultiplied BGRA DIB selected into its own memory DC.
pub struct Picture {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}
impl Picture {
    pub fn pixels(&self) -> &[u8] {
        // SAFETY: the DIB section stays alive and selected for as long as self.
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize) }
    }
}
impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: our own DC and bitmap, the original object selected back first.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Coverage (0..1) of a rounded rectangle at a pixel centre.
fn rounded(x: f32, y: f32, r: [f32; 4], radius: f32) -> f32 {
    let (hw, hh) = ((r[2] - r[0]) / 2., (r[3] - r[1]) / 2.);
    let radius = radius.min(hw).min(hh).max(0.);
    let (qx, qy) = (
        (x - (r[0] + hw)).abs() - (hw - radius),
        (y - (r[1] + hh)).abs() - (hh - radius),
    );
    let d = qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - radius;
    (0.5 - d).clamp(0., 1.)
}
/// Premultiplied source-over of a straight colour at coverage `a`.
fn over(p: &mut [u8], rgb: u32, a: f32) {
    if a <= 0. {
        return;
    }
    let k = 1. - a;
    for (i, c) in [rgb & 0xff, (rgb >> 8) & 0xff, (rgb >> 16) & 0xff, 255]
        .into_iter()
        .enumerate()
    {
        p[i] = (c as f32 * a + f32::from(p[i]) * k).round() as u8;
    }
}

/// A cleared premultiplied BGRA DIB of `w` x `h` pixels in its own memory DC.
fn dib(w: i32, h: i32) -> Result<Picture> {
    // SAFETY: a memory DC and DIB section owned by the returned Picture.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(E_FAIL.into());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) if !bits.is_null() => b,
            other => {
                let _ = DeleteDC(dc);
                return Err(other.err().unwrap_or(E_FAIL.into()));
            }
        };
        let old = SelectObject(dc, bitmap.into());
        Ok(Picture {
            dc,
            bitmap,
            old,
            bits: bits.cast(),
            w,
            h,
        })
    }
}
/// Draws the feedback at `scale` (1 = 96 DPI), off screen.
pub fn render(level: Level, scale: f32) -> Result<Picture> {
    let s = scale.clamp(0.5, 4.);
    let px = |d: f32| (d * s).round() as i32;
    let (w, h) = (px(W), px(H));
    let red = level.flag && matches!(level.kind, Kind::Volume | Kind::Mic);
    let tint = if red { 0xff453a } else { 0xffffff };
    let pic = dib(w, h)?;
    let dc = pic.dc;
    // SAFETY: the DIB section belongs to `pic`; text is drawn into it only (GDI,
    // grayscale antialiasing) and read back after GdiFlush.
    unsafe {
        let buf = std::slice::from_raw_parts_mut(pic.bits, (w * h * 4) as usize);
        buf.fill(0);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xffffff));
        let text = |faces: &[PCWSTR], size: f32, weight: i32, s: &str, r: [f32; 4], align| {
            // DrawTextW with no characters is skipped (an empty Mic value).
            for (i, face) in faces.iter().enumerate().filter(|_| !s.is_empty()) {
                let font = CreateFontW(
                    -px(size),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_TT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    0,
                    *face,
                );
                let before = SelectObject(dc, font.into());
                let mut got = [0u16; 64];
                let n = GetTextFaceW(dc, Some(&mut got)).max(0) as usize;
                // A missing symbol font is substituted silently: try the next one.
                let name = &got[..got.iter().position(|&c| c == 0).unwrap_or(n.min(64))];
                let found = name == face.as_wide();
                if found || i + 1 == faces.len() {
                    let mut rect = RECT {
                        left: px(r[0]),
                        top: px(r[1]),
                        right: px(r[2]),
                        bottom: px(r[3]),
                    };
                    let mut u: Vec<u16> = s.encode_utf16().collect();
                    DrawTextW(
                        dc,
                        &mut u,
                        &mut rect,
                        align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                    );
                }
                SelectObject(dc, before);
                let _ = DeleteObject(font.into());
                if found {
                    break;
                }
            }
        };
        let glyph = crate::hud::icon(level).unwrap_or('\u{e706}').to_string();
        let icons = [w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")];
        text(&icons, 22., 400, &glyph, [12., 0., 48., H], DT_CENTER);
        let bar = crate::hud::has_track(level.kind) || level.kind == Kind::Keyboard;
        let label = match level.kind {
            Kind::Volume => "Volume",
            Kind::Brightness => "Brightness",
            Kind::Keyboard => "Keyboard light",
            Kind::Charger => "Battery",
            Kind::Mic if level.flag => "Mic muted",
            Kind::Mic => "Mic on",
            Kind::Mode => crate::logic::mode_of(level.value).0,
        };
        let ui = [w!("Segoe UI")];
        let row = if bar {
            [54., 7., 222., 29.]
        } else {
            [54., 0., 222., H]
        };
        text(&ui, 15., 600, label, row, DT_LEFT);
        text(&ui, 15., 600, &crate::hud::value_text(level), row, DT_RIGHT);
        let _ = GdiFlush();
        let cover: Vec<u8> = buf
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0].max(p[1]).max(p[2]))
            .collect();
        buf.fill(0);
        let (fw, fh) = (w as f32, h as f32);
        let track = [
            px(54.) as f32,
            px(33.) as f32,
            px(222.) as f32,
            px(39.) as f32,
        ];
        let mut fill = track;
        fill[2] = track[0] + (track[2] - track[0]) * level.value.clamp(0., 1.);
        for (i, p) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % w) as f32 + 0.5, (i as i32 / w) as f32 + 0.5);
            over(p, 0x1c1c1e, 0.84 * rounded(x, y, [0., 0., fw, fh], fh / 2.));
            if bar {
                over(p, 0xffffff, 0.22 * rounded(x, y, track, 3. * s));
                over(p, tint, rounded(x, y, fill, 3. * s));
            }
            over(p, tint, f32::from(cover[i]) / 255.);
        }
        Ok(pic)
    }
}

fn blend(alpha: u8) -> BLENDFUNCTION {
    BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    }
}

/// What a picture shows and where: (kind, value in 0.1 %, flag, scale, x, y).
type Shown = (Kind, i32, bool, u32, i32, i32);
/// The one feedback window, made hidden at start and reused.
pub struct GameOsd {
    hwnd: HWND,
    shown: Option<Instant>,
    /// When it last became visible (the 60 ms appear ramp runs from here).
    appeared: Option<Instant>,
    alpha: u8,
    picture: Option<(Shown, Picture)>,
    /// A mute flip while shown: (old picture, blend buffer, start, steps shown).
    tint: Option<(Picture, Picture, Instant, u8)>,
}
/// Same feedback, only muted/unmuted: its colour crossfades instead of snapping.
fn tint_only(a: Shown, b: Shown) -> bool {
    a.0 == b.0 && a.2 != b.2 && (a.3, a.4, a.5) == (b.3, b.4, b.5)
}
/// The mute crossfade: 120 ms in 4 steps (one blend of two cached pictures each).
const TINT: Duration = Duration::from_millis(120);
const TINT_STEPS: u8 = 4;
/// Premultiplied blend of two same-size pictures, `k` of `n` of the way to `b`.
fn blend_into(out: &mut [u8], a: &[u8], b: &[u8], k: u8, n: u8) {
    let (k, n) = (u16::from(k), u16::from(n));
    for ((o, x), y) in out.iter_mut().zip(a).zip(b) {
        *o = ((u16::from(*x) * (n - k) + u16::from(*y) * k + n / 2) / n) as u8;
    }
}
impl GameOsd {
    pub fn new() -> Result<Self> {
        // SAFETY: a plain STATIC popup owned by this thread; it is never activated, and as a
        // layered window it paints only what UpdateLayeredWindow gives it.
        let hwnd = unsafe {
            CreateWindowExW(
                STYLE,
                w!("STATIC"),
                w!("Glass key feedback"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )?
        };
        Ok(Self {
            hwnd,
            shown: None,
            appeared: None,
            alpha: 0,
            picture: None,
            tint: None,
        })
    }
    /// Shows (or updates in place) the feedback at the top of the game's screen.
    pub fn show(&mut self, level: Level, now: Instant) -> Result<()> {
        // SAFETY: read-only monitor queries; our own layered window is updated and raised
        // with SWP_NOACTIVATE, so focus and the foreground window stay with the game.
        unsafe {
            let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(mon, &mut info).as_bool() {
                return Err(E_FAIL.into());
            }
            let (mut dpi, mut y) = (96, 96);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
            let scale = dpi.max(48) as f32 / 96.;
            let r = info.rcMonitor;
            let w = (W * scale).round() as i32;
            let at = POINT {
                x: (r.left + r.right - w) / 2,
                y: r.top + (TOP * scale).round() as i32,
            };
            let key = (
                level.kind,
                (level.value * 1000.).round() as i32,
                level.flag,
                dpi,
                at.x,
                at.y,
            );
            if !IsWindowVisible(self.hwnd).as_bool() {
                self.appeared = Some(now);
            }
            let full = self
                .appeared
                .map_or(255, |t| logic::osd_ramp(now.saturating_duration_since(t)));
            if self.picture.as_ref().is_none_or(|(k, _)| *k != key) {
                let pic = render(level, scale)?;
                let shown =
                    IsWindowVisible(self.hwnd).as_bool() && self.alpha == 255 && full == 255;
                let from = self
                    .picture
                    .take()
                    .filter(|(k, _)| shown && tint_only(*k, key))
                    .map(|(_, p)| p);
                self.tint = None;
                if let Some(from) = from {
                    // The old picture stays up; `tick` blends it into the new one.
                    self.tint = Some((from, dib(pic.w, pic.h)?, now, 0));
                    self.picture = Some((key, pic));
                    self.shown = Some(now);
                    return Ok(());
                }
                UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    Some(&at),
                    Some(&SIZE {
                        cx: pic.w,
                        cy: pic.h,
                    }),
                    Some(pic.dc),
                    Some(&POINT::default()),
                    COLORREF(0),
                    Some(&blend(full)),
                    ULW_ALPHA,
                )?;
                self.picture = Some((key, pic));
            } else if self.alpha != full {
                // Same picture mid-fade: only its alpha comes back.
                UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    None,
                    None,
                    None,
                    None,
                    COLORREF(0),
                    Some(&blend(full)),
                    ULW_ALPHA,
                )?;
            }
            // Raise once per appearance; repeats while shown leave the z-order alone.
            if !IsWindowVisible(self.hwnd).as_bool() {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                )?;
            }
            self.alpha = full;
        }
        self.shown = Some(now);
        Ok(())
    }
    pub fn dismiss_mic(&mut self, at: Instant) {
        if self.shown == Some(at)
            && self
                .picture
                .as_ref()
                .is_some_and(|(k, _)| k.0.ghelper_key())
        {
            self.hide();
        }
    }
    // A mode change can itself switch the display out of borderless mode.
    pub fn keep_borderless(&mut self, full: bool, exclusive: bool) {
        if self.shown.is_some() && (!full || exclusive) {
            self.hide();
        }
    }
    fn hide(&mut self) {
        // SAFETY: only our own no-activate feedback window, never the game.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.shown = None;
        self.appeared = None;
        self.tint = None;
    }
    /// The fade: only the window's constant alpha changes; hidden once its life is over.
    /// Overlapping tint and opacity changes share one frame deadline.
    pub fn tick(&mut self, mut now: Instant) {
        let Some(at) = self.shown else { return };
        let ramping = self.appeared.is_some_and(|t| now < t + logic::OSD_RAMP);
        if (self.tint.is_some() || ramping || now >= at + logic::LIFE - logic::FADE_OUT)
            && glass_ui::pacing::wait().is_ok()
        {
            now = Instant::now();
        }
        self.tint_step();
        // SAFETY: our own window; hiding a window that never had focus moves no focus.
        unsafe {
            let ramp = self
                .appeared
                .map_or(255, |t| logic::osd_ramp(now.saturating_duration_since(t)));
            match logic::osd_alpha(now.saturating_duration_since(at)).map(|a| a.min(ramp)) {
                None => {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                    self.shown = None;
                    self.appeared = None;
                }
                Some(a) if a != self.alpha => {
                    let _ = UpdateLayeredWindow(
                        self.hwnd,
                        None,
                        None,
                        None,
                        None,
                        None,
                        COLORREF(0),
                        Some(&blend(a)),
                        ULW_ALPHA,
                    );
                    self.alpha = a;
                }
                _ => {}
            }
        }
    }
    /// One step of the mute crossfade, on the composition clock: blend the old and the
    /// new picture and hand the mix to the window (the alpha is kept).
    fn tint_step(&mut self) {
        let Some((from, mix, at, done)) = &mut self.tint else {
            return;
        };

        let step = ((at.elapsed().as_secs_f32() / TINT.as_secs_f32() * f32::from(TINT_STEPS))
            as u8)
            .min(TINT_STEPS);
        if step == *done {
            return;
        }
        *done = step;
        let Some((_, to)) = &self.picture else {
            self.tint = None;
            return;
        };
        let last = step >= TINT_STEPS;
        let src = if last {
            to.dc
        } else {
            let n = mix.pixels().len();
            // SAFETY: `mix` owns its DIB; it has the same size as both pictures.
            let out = unsafe { std::slice::from_raw_parts_mut(mix.bits, n) };
            blend_into(out, from.pixels(), to.pixels(), step, TINT_STEPS);
            mix.dc
        };
        // SAFETY: our own layered window and a DC we own; position and size unchanged.
        unsafe {
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                None,
                Some(&SIZE { cx: to.w, cy: to.h }),
                Some(src),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend(self.alpha)),
                ULW_ALPHA,
            );
        }
        if last {
            self.tint = None;
        }
    }
    /// When the loop must wake next for the fade (None while hidden). During the fade it
    /// is now: `tick` blocks on the composition clock, so steps follow the display rate.
    pub fn next(&self, now: Instant) -> Option<Instant> {
        if self.tint.is_some()
            || self
                .appeared
                .is_some_and(|t| self.shown.is_some() && now < t + logic::OSD_RAMP)
        {
            return Some(now);
        }
        let fade = self.shown? + logic::LIFE - logic::FADE_OUT;
        Some(fade.max(now))
    }
}
impl Drop for GameOsd {
    fn drop(&mut self) {
        // SAFETY: our own window, destroyed on the thread that made it.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_window_never_activates_and_takes_no_clicks() -> Result<()> {
        let osd = GameOsd::new()?;
        // SAFETY: reads of our own hidden window.
        let (ex, visible) = unsafe {
            (
                GetWindowLongW(osd.hwnd, GWL_EXSTYLE) as u32,
                IsWindowVisible(osd.hwnd).as_bool(),
            )
        };
        for flag in [
            WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST,
            WS_EX_LAYERED,
            WS_EX_TRANSPARENT,
        ] {
            assert_eq!(ex & flag.0, flag.0, "{flag:?}");
        }
        assert!(!visible, "made hidden; shown only for a key press");
        assert_eq!(osd.next(Instant::now()), None);
        Ok(())
    }
    #[test]
    fn a_mode_change_cannot_leave_game_feedback_in_exclusive_or_on_desktop() -> Result<()> {
        let mut osd = GameOsd::new()?;
        let now = Instant::now();
        for (full, exclusive) in [(true, true), (false, false)] {
            osd.shown = Some(now);
            osd.appeared = Some(now);
            osd.keep_borderless(true, false);
            assert_eq!(osd.shown, Some(now));
            osd.keep_borderless(full, exclusive);
            assert_eq!(osd.next(now), None);
            assert!(osd.appeared.is_none());
        }
        Ok(())
    }
    #[test]
    fn mute_flip_crossfades_in_steps() -> Result<()> {
        let level = |flag| Level {
            kind: Kind::Volume,
            value: 0.5,
            flag,
        };
        let key = |flag| (Kind::Volume, 500, flag, 96, 0, 0);
        assert!(tint_only(key(false), key(true)));
        assert!(!tint_only(key(false), key(false)));
        assert!(!tint_only(key(false), (Kind::Mic, 500, true, 96, 0, 0)));
        let (a, b) = (render(level(false), 1.)?, render(level(true), 1.)?);
        let mix = dib(a.w, a.h)?;
        let n = mix.pixels().len();
        // SAFETY: `mix` owns its DIB of the same size.
        let out = unsafe { std::slice::from_raw_parts_mut(mix.bits, n) };
        blend_into(out, a.pixels(), b.pixels(), 2, 4);
        let i = a
            .pixels()
            .iter()
            .zip(b.pixels())
            .position(|(x, y)| x.abs_diff(*y) > 100)
            .expect("the muted picture differs");
        let (x, y, m) = (a.pixels()[i], b.pixels()[i], mix.pixels()[i]);
        assert!(m.abs_diff(((u16::from(x) + u16::from(y)) / 2) as u8) <= 1);
        blend_into(out, a.pixels(), b.pixels(), 4, 4);
        assert_eq!(mix.pixels(), b.pixels());
        Ok(())
    }
    #[test]
    fn hidden_picture_of_the_feedback() -> Result<()> {
        let level = |kind, value, flag| Level { kind, value, flag };
        for scale in [1., 2.] {
            let pic = render(level(Kind::Mic, 0., true), scale)?;
            let (w, h) = (pic.w as usize, pic.h as usize);
            assert_eq!((w, h), ((W * scale) as usize, (H * scale) as usize));
            let px = |x: usize, y: usize| &pic.pixels()[(y * w + x) * 4..][..4];
            assert_eq!(px(0, 0)[3], 0, "rounded corner is clear");
            let pill = px(w - h, h / 2);
            assert!(
                (200..=220).contains(&pill[3]),
                "dark glassless pill {pill:?}"
            );
            // Muted: the icon and words are red (premultiplied, red channel strongest).
            let lit = pic
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[2] > 200 && p[1] < 120);
            assert!(
                lit.count() > 40 * scale as usize,
                "red symbol and words drawn"
            );
            let vol = render(level(Kind::Volume, 0.5, false), scale)?;
            let row = (36. * scale) as usize * vol.w as usize;
            let at = |x: f32| vol.pixels()[(row + (x * scale) as usize) * 4];
            assert!(at(70.) > 200 && at(200.) < 120, "half-filled bar");
        }
        Ok(())
    }
}
