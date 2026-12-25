//! One bounded sample before reveal, taken wide enough for the panel to grow into (`room`), and
//! one more only when a plate leaves it or what is behind changed. Never flush DWM or use the
//! general image cache; the raw read lives exactly as long as a picture cut from it (`Taken`),
//! under the same privacy watch. Display affinity is touched in one place only: our own visible
//! window is left out of that one later read (`Excluded`), or it would photograph itself.
use super::*;
use windows::Graphics::SizeInt32;
use windows::Win32::{
    Graphics::{Direct2D::*, Dwm::*, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Gdi::*},
    System::{Registry::*, Threading::*, WinRT::Composition::ICompositionDrawingSurfaceInterop2},
    UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
    UI::WindowsAndMessaging::*,
};

// An external acceptance check can distinguish a sampled panel from
// native frost without capturing any window. Publish only a boolean.
const ATTACHED: windows::core::PCWSTR = windows::core::w!("GlassV2.LensAttached");
pub(super) struct Attached(HWND);
impl Drop for Attached {
    fn drop(&mut self) {
        // SAFETY: only clear our own non-owning, boolean window property.
        unsafe {
            let _ = RemovePropW(self.0, ATTACHED);
        }
    }
}
/// A plate's still picture, bent at its rim.
pub(crate) struct Picture {
    sprite: SpriteVisual,
    /// Its blur (`Look::soft`).
    pub(super) look: CompositionPropertySet,
    kind: Still,
    /// The plate it was cut for: its screen rectangle [x, y, w, h].
    at: [i32; 4],
    /// Its window and where that stood.
    hwnd: HWND,
    origin: [i32; 2],
    /// A pop-up's: it has a longest life (`LIFE`).
    small: bool,
    born: Instant,
    /// The other apps' windows it shows (`Still::Screen`).
    behind: Vec<Placed>,
    /// Every window that was in its read, Glass's own too (`windows_in`).
    over: Vec<isize>,
    /// The wallpaper it shows (`Still::Wall`).
    wall: u64,
    /// The read it was cut from: a plate that moves or resizes inside it is cut again.
    kept: Option<Rc<Taken>>,
    /// Mean brightness, 0..1.
    light: f32,
    /// Its darkest and brightest parts (`spread`): what the words must still read over.
    range: [f32; 2],
    /// The front window when it was read, and since when another one has been.
    front: isize,
    turned: Option<Instant>,
    /// It fades in: the live bands stay under it until then.
    arriving: Option<Done>,
    /// What it is drawn on, and the scale it was cut at: a retake draws over it.
    surface: CompositionDrawingSurface,
    source: CompositionSurfaceBrush,
    /// The screen rectangle the surface covers: the plate, or more after a resize.
    span: [i32; 4],
    /// Held to the screen (`Tune::pin`), not stretched over the plate.
    pinned: bool,
    scale: f32,
    /// Reads in a row that were soon out of date again.
    tries: u32,
    /// Keeps the privacy watch awake while a screen picture is up.
    _held: Option<Held>,
    _attached: Option<Attached>,
}
impl Picture {
    pub(super) fn range(&self) -> [f32; 2] {
        self.range
    }
}
impl Tune {
    /// Only at the end of a picture nobody may see (a hidden window, a privacy refusal).
    pub(super) fn clear_sample(&self) {
        self.want.take();
        for s in (self.sample.take().map(|p| p.sprite))
            .into_iter()
            .chain(self.fading.take().map(|(s, _)| s))
        {
            let _ = s.SetIsVisible(false);
            if let Some(group) = &self.group {
                let _ = group.Children().and_then(|v| v.Remove(&s));
            }
        }
        self.expose();
        self.judge(true);
    }
    /// The picture is no longer what lies behind: the live glass under it takes over in 150 ms.
    pub(super) fn fade_sample(&self, motion: crate::Motion) {
        let Some(old) = self.sample.take() else {
            return;
        };
        self.expose();
        let sprite = old.sprite.clone();
        // The privacy watch lets go now, not when the fade lands.
        drop(old);
        self.judge(true);
        if let Some((before, _)) = self.fading.take()
            && let Some(group) = &self.group
        {
            let _ = group.Children().and_then(|v| v.Remove(&before));
        }
        let done = (!motion.instant)
            .then(|| fade(&sprite, 0., motion).ok())
            .flatten();
        match done {
            Some(done) => {
                self.fading.replace(Some((sprite, done)));
            }
            None => {
                if let Some(group) = &self.group {
                    let _ = group.Children().and_then(|v| v.Remove(&sprite));
                }
                self.blank_owed();
            }
        }
    }
    /// A picture is owed and the old one is no longer seen: its pixels go (it is the whole
    /// plate's read, and nothing watches for it now).
    fn blank_owed(&self) {
        if let Some(want) = self.want.borrow().as_ref() {
            let _ = redraw(&want.surface, &[0; 16], [2, 2]);
        }
    }
    /// A fade that landed: the picture that left is released, the bands under one that
    /// arrived are not drawn.
    fn land(&self) {
        if self
            .fading
            .borrow()
            .as_ref()
            .is_some_and(|f| f.1.finished())
            && let Some((s, _)) = self.fading.take()
            && let Some(group) = &self.group
        {
            let _ = group.Children().and_then(|v| v.Remove(&s));
            self.blank_owed();
        }
        if let Some(p) = self.sample.borrow_mut().as_mut()
            && p.arriving.as_ref().is_some_and(Done::finished)
        {
            p.arriving = None;
        }
        self.expose();
    }
    /// The picture is fully in, so nothing needs to be drawn under its rim.
    pub(super) fn pictured(&self) -> bool {
        (self.sample.borrow().as_ref()).is_some_and(|p| p.arriving.is_none())
    }
    /// The picture up, or the one owed, shows other apps' windows (not the wallpaper).
    pub(super) fn over_windows(&self) -> bool {
        self.want.borrow().is_some()
            || (self.sample.borrow().as_ref()).is_some_and(|p| p.kind == Still::Screen)
    }
    /// The wallpaper and the plate the picture up now was cut for.
    pub(super) fn wall(&self) -> Option<(u64, [i32; 4])> {
        (self.sample.borrow().as_ref())
            .filter(|p| p.kind == Still::Wall)
            .map(|p| (p.wall, p.at))
    }
    /// Take the picture off its plate.
    fn release(&self) -> Option<Picture> {
        let picture = self.sample.take()?;
        let group = self.group.as_ref()?;
        group.Children().ok()?.Remove(&picture.sprite).ok()?;
        Some(picture)
    }
    fn put(&self, sprite: &SpriteVisual) -> Result<()> {
        let children = self.group.as_ref().ok_or(E_FAIL)?.Children()?;
        // Over the blurred body and its live bands, under the lit rim and the plate's tint, so
        // the dim is even across the plate and no strip shows.
        match &self.light {
            Some(light) => children.InsertBelow(sprite, light),
            None => children.InsertAtTop(sprite),
        }
    }
}
/// Fade a picture to `to` in 150 ms (the time Reduce motion keeps for a crossfade).
pub(super) fn fade(sprite: &impl Interface, to: f32, motion: crate::Motion) -> Result<Done> {
    let sprite: Visual = sprite.cast()?;
    let c = sprite.Compositor()?;
    crate::effects::batch(&c, || {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1., to, &crate::Curve::Out.easing(&c)?)?;
        a.SetDuration(if motion.fade {
            motion.fade_duration()
        } else {
            crate::effects::time(150., motion)
        })?;
        sprite.StartAnimation(h!("Opacity"), &a)
    })
}
/// The old cut leaving over the new one while the plate's spring runs: its rim dissolves.
fn fade_out(sprite: &impl Interface, motion: crate::Motion, ms: f32) -> Result<Done> {
    let sprite: Visual = sprite.cast()?;
    let c = sprite.Compositor()?;
    crate::effects::batch(&c, || {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1., 0., &crate::Curve::Standard.easing(&c)?)?;
        a.SetDuration(crate::effects::time(ms, motion))?;
        sprite.StartAnimation(h!("Opacity"), &a)
    })
}
/// Back to filling its plate.
fn unpin(source: &CompositionSurfaceBrush) -> Result<()> {
    source.StopAnimation(h!("Offset"))?;
    source.SetOffset(Vector2::default())?;
    source.SetScale(Vector2::new(1., 1.))?;
    source.SetHorizontalAlignmentRatio(0.5)?;
    source.SetVerticalAlignmentRatio(0.5)?;
    source.SetStretch(CompositionStretch::Fill)
}
/// About as long as the `smooth` spring that resizes a panel takes to come to rest.
const RESIZE_MS: f32 = 300.;
/// What a plate that is mounted again hands to its successor.
type Kept = (Option<Picture>, Option<Want>, Maker);
type Maker = Option<(CompositionGraphicsDevice, CompositionEffectFactory)>;
impl Lighting {
    pub(crate) fn clear_sample(&self) {
        if let Some(t) = &self.tune {
            t.clear_sample();
        }
    }
    pub(crate) fn fade_picture(&self) {
        if let Some(t) = &self.tune {
            t.fade_sample(crate::input::feel());
        }
    }
    /// Take the picture, and one that is owed, off a plate about to be mounted again.
    pub(crate) fn release_picture(&self) -> Option<Kept> {
        let t = self.tune.as_ref()?;
        let kept = (t.release(), t.want.take(), t.maker.borrow().clone());
        if let (Some(want), Some(group)) = (&kept.1, &t.group) {
            // It may still be on its way out here, and a visual has one parent.
            let _ = group.Children().and_then(|v| v.Remove(&want.sprite));
        }
        (kept.0.is_some() || kept.1.is_some()).then_some(kept)
    }
    /// The same plate mounted again (the theme, the power source or its size changed): it keeps
    /// the picture it had and the one it is owed. `drop_moved` follows and judges the size.
    pub(crate) fn adopt(&self, (picture, want, maker): Kept) -> Result<()> {
        let Some(t) = self.tune.as_ref().filter(|t| t.body.is_some()) else {
            return Ok(());
        };
        let sprites = picture.iter().map(|p| &p.sprite);
        for sprite in sprites.chain(want.iter().map(|w| &w.sprite)) {
            t.bind(sprite)?;
        }
        if let Some(p) = &picture {
            t.put(&p.sprite)?;
        }
        t.sample.replace(picture);
        t.want.replace(want);
        t.maker.replace(maker);
        t.judge(false);
        t.apply(t.t.get())
    }
}
/// The tone of what the picture under this host's plate shows.
pub(crate) fn light_behind(lights: &HashMap<usize, Lighting>) -> Option<f32> {
    let mut all = lights.values().filter_map(|l| l.tune.as_ref());
    all.find_map(|t| t.sample.borrow().as_ref().map(|p| p.light))
}
/// After a move or a new layout: a picture whose plate is not where it was cut for fades.
pub(crate) fn drop_moved(
    ui: &Ui,
    hwnd: HWND,
    tree: &Node,
    lights: &HashMap<usize, Lighting>,
    s: f32,
    margin: i32,
) {
    for (t, at) in placed(hwnd, tree, lights, s, margin) {
        let moved = t.sample.borrow().as_ref().is_some_and(|p| p.at != at);
        // The plate is about to travel or grow: what is seen through it must not.
        if moved
            && on_screen(hwnd)
            && let Some(p) = t.sample.borrow_mut().as_mut()
        {
            let _ = t.pin(p);
        }
        if moved && on_screen(hwnd) && t.recut(ui, at, Instant::now()).is_ok_and(|done| done) {
        } else if moved && on_screen(hwnd) {
            t.outdate(at, Instant::now(), crate::input::feel(), true);
        } else if moved {
            t.clear_sample();
        } else if let Some(p) = t.sample.borrow_mut().as_mut() {
            // The window moved or grew round a plate that stayed where it was: still true.
            let mut r = RECT::default();
            // SAFETY: only the owning host's HWND.
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
                p.origin = [r.left, r.top];
                // (Also after a remount: the layers it is held by may be new ones.)
                if p.pinned {
                    let _ = t.pin(p);
                }
            }
        }
        if let Some(want) = t.want.borrow_mut().as_mut() {
            // A second layout before the read: the plate is somewhere else, or another size.
            want.scale = s;
            let mut r = RECT::default();
            // SAFETY: only the owning host's HWND.
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
                let plate = [at[0] - r.left, at[1] - r.top, at[2], at[3]];
                if !want.small && plate != want.plate {
                    want.next = want.next.max(Instant::now() + BIG_REST);
                }
                want.plate = plate;
            }
        }
    }
}
use crate::effects::Done;
use glass_sys::desktop::{Placed, WindowEvents};
use std::time::{Duration, Instant};
thread_local! {static CHECK: Cell<Option<Instant>> = const{Cell::new(None)};}
const INTERVAL: Duration = Duration::from_millis(300);
/// A picture of the screen on a small pop-up lives this long at most: a video behind it moves
/// on without any window event. Then it is read once more.
const LIFE: Duration = Duration::from_secs(30);
/// While a retake is owed: what lies behind rests once two looks this far apart agree.
const LOOK: Duration = Duration::from_millis(60);
/// How long a big panel's size has to stand before its picture is read again (or a list that
/// changes with every letter would blink frosted and clear).
const BIG_REST: Duration = Duration::from_millis(300);
/// How long a plate stays clear on the old picture's brightness while its retake waits; a
/// longer drag makes it solid, so its words stay readable.
const KEEP: Duration = Duration::from_millis(400);
/// A picture out of date sooner than this counts as a change that goes on: each such read waits
/// twice as long as the last, up to 32 looks (2 s), so nothing behind can make us read in a loop.
const SOON: Duration = Duration::from_secs(3);
/// A pop-up's picture left because what is behind it changed, and it is still up: all that is
/// needed to read once more. One brightness number of the old picture, none of its pixels.
pub(crate) struct Want {
    sprite: SpriteVisual,
    look: CompositionPropertySet,
    surface: CompositionDrawingSurface,
    source: CompositionSurfaceBrush,
    /// Its picture has a longest life (`LIFE`): a pop-up's.
    small: bool,
    hwnd: HWND,
    scale: f32,
    /// The plate in its window: [x, y, w, h].
    plate: [i32; 4],
    /// The old picture's `range`, while it still says how strong the tint must be.
    pub(super) light: Option<[f32; 2]>,
    since: Instant,
    next: Instant,
    seen: Behind,
    /// A window may still have been flying at the last read: this is the one after it.
    again: bool,
    /// The picture still up is the old one (`outdate` kept it): it leaves if no new one comes.
    stale: bool,
    tries: u32,
    /// The picture was watched (not a proof host's).
    watched: bool,
}
/// Where our window stands and what lies behind the plate.
type Behind = ([i32; 2], Vec<Placed>);
#[cfg(test)]
thread_local! { static BEHIND: RefCell<Vec<Placed>> = const { RefCell::new(Vec::new()) }; }
fn behind(hwnd: HWND, [x, y, w, h]: [i32; 4]) -> Option<Behind> {
    let mut r = RECT::default();
    // SAFETY: only the owning host's HWND.
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    #[cfg(test)]
    if FAKE.get() {
        return Some(([r.left, r.top], BEHIND.with_borrow(Clone::clone)));
    }
    let rect = RECT {
        left: r.left + x,
        top: r.top + y,
        right: r.left + x + w,
        bottom: r.top + y + h,
    };
    let windows = glass_sys::desktop::stacked_at(rect, Some(hwnd)).1;
    Some(([r.left, r.top], windows))
}
/// Our own window left out of screen reads for as long as this lives.
struct Excluded(HWND, u32);
impl Excluded {
    fn new(hwnd: HWND) -> Option<Self> {
        let mut old = 0;
        // SAFETY: only the owning host's HWND, on its thread.
        unsafe {
            GetWindowDisplayAffinity(hwnd, &mut old).ok()?;
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).ok()?;
        }
        Some(Self(hwnd, old))
    }
}
impl Drop for Excluded {
    fn drop(&mut self) {
        // SAFETY: the same window, its own earlier value.
        let _ = unsafe { SetWindowDisplayAffinity(self.0, WINDOW_DISPLAY_AFFINITY(self.1)) };
    }
}
/// Draw `pixels` (premultiplied BGRA) over a picture's surface.
fn redraw(surface: &CompositionDrawingSurface, pixels: &[u8], [w, h]: [i32; 2]) -> Result<()> {
    surface.Resize(SizeInt32 {
        Width: w,
        Height: h,
    })?;
    let interop = surface.cast::<ICompositionDrawingSurfaceInterop2>()?;
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.,
        dpiY: 96.,
        ..Default::default()
    };
    let size = D2D_SIZE_U {
        width: w as u32,
        height: h as u32,
    };
    // SAFETY: `pixels` holds w * h * 4 bytes. One balanced draw, ended even on failure.
    unsafe {
        let mut at = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut at)?;
        dc.SetDpi(96., 96.);
        dc.Clear(None);
        let bitmap = dc.CreateBitmap(size, Some(pixels.as_ptr().cast()), 4 * w as u32, &props);
        let drawn = bitmap.map(|bitmap| {
            let to = D2D_RECT_F {
                left: at.x as f32,
                top: at.y as f32,
                right: (at.x + w) as f32,
                bottom: (at.y + h) as f32,
            };
            let how = D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR;
            dc.DrawBitmap(&bitmap, Some(&to), 1., how, None, None);
        });
        drop(dc);
        interop.EndDraw()?;
        drawn
    }
}
impl Tune {
    /// The picture up now is no longer what lies behind the plate, which now lies at `at` on
    /// screen. A pop-up's is owed again; a big panel's only when `ours`: its own new layout
    /// moved or resized the plate (a page change), and it would stay frosted until closed.
    /// That panel's old picture stays up meanwhile, while the windows behind it are the same:
    /// the new one crosses over it, never up from nothing.
    pub(super) fn outdate(&self, at: [i32; 4], now: Instant, motion: crate::Motion, ours: bool) {
        let keeps = (self.sample.borrow().as_ref())
            .filter(|p| ours && !p.small && p.kind == Still::Screen)
            .and_then(|p| same_behind(p, at));
        let want = self.sample.borrow().as_ref().and_then(|p| {
            if p.kind != Still::Screen || !(p.small || ours) {
                return None;
            }
            let soon = now.saturating_duration_since(p.born) < SOON;
            let tries = if soon { p.tries } else { 0 };
            let mut r = RECT::default();
            // SAFETY: only the owning host's HWND.
            unsafe { GetWindowRect(p.hwnd, &mut r) }.ok()?;
            let plate = [at[0] - r.left, at[1] - r.top, at[2], at[3]];
            Some(Want {
                sprite: p.sprite.clone(),
                look: p.look.clone(),
                surface: p.surface.clone(),
                source: p.source.clone(),
                small: p.small,
                hwnd: p.hwnd,
                scale: p.scale,
                plate,
                light: Some(p.range),
                since: now,
                // A big panel resizes as its results change: read once that stops.
                next: now
                    + (LOOK * (1 << tries.min(5))).max(if p.small {
                        Duration::ZERO
                    } else {
                        BIG_REST
                    }),
                seen: behind(p.hwnd, plate)?,
                again: keeps.is_some(),
                stale: keeps.is_some(),
                tries,
                watched: CHECK.get().is_some(),
            })
        });
        if want.is_some() {
            // Keeps the privacy check current until the read.
            demand();
        }
        let keeps = keeps.filter(|_| want.is_some());
        self.want.replace(want);
        match keeps {
            // (Held where it is: `drop_moved` pinned it.)
            Some(behind) => {
                if let Some(p) = self.sample.borrow_mut().as_mut() {
                    (p.at, p.behind) = (at, behind);
                }
            }
            None => self.fade_sample(motion),
        }
    }
    /// An old picture that was kept goes: no new one is coming.
    fn give_up(&self, stale: bool) {
        if stale {
            self.fade_sample(crate::input::feel());
        }
        self.judge(true);
    }
    /// The plate moved or changed size over pixels already read, with the same windows behind:
    /// they are cut and bent again for `at`, so nothing is read and nothing is hidden from a
    /// capture. False: that cannot be done from what was read.
    fn recut(&self, ui: &Ui, at: [i32; 4], now: Instant) -> Result<bool> {
        let (kept, hwnd, scale, born, small, was) = {
            let sample = self.sample.borrow();
            let Some(p) = sample.as_ref().filter(|p| p.kind == Still::Screen) else {
                return Ok(false);
            };
            let Some(kept) = p.kept.clone() else {
                return Ok(false);
            };
            // While the last cut still crosses over, the plate may be anywhere it has been.
            let was = if self.crossing(p) { p.span } else { p.at };
            (kept, p.hwnd, p.scale, p.born, p.small, was)
        };
        let [x, y, w, h] = at;
        let [a, b, c, d] = kept.shot.rect;
        if x < a
            || y < b
            || x + w > a + c
            || y + h > b + d
            || (small && now.saturating_duration_since(born) >= LIFE)
            || !tint::lens_sample()
            || game_active()
            || screen_off()
            // (A proof or test picture has no watch.)
            || (CHECK.get().is_some() && !allowed())
        {
            return Ok(false);
        }
        let rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let shown: Vec<Placed> = (kept.behind.iter())
            .filter(|(_, [l, t, r, b])| *l < rect.right && x < *r && *t < rect.bottom && y < *b)
            .copied()
            .collect();
        let (front, behind) = stacked(rect, Some(hwnd));
        if !unchanged(&shown, &front, &behind) {
            return Ok(false);
        }
        let mut origin = RECT::default();
        // SAFETY: only the owning host's HWND.
        unsafe { GetWindowRect(hwnd, &mut origin)? };
        let step = kept.shot.step;
        // Everything between the old outline and the new one, so no frame has a gap.
        let mut span = union([was, at].into_iter()).unwrap_or(at);
        span = kept.shot.around(span, (SLIDE * scale) as i32);
        if span[0] < a || span[1] < b || span[0] + span[2] > a + c || span[1] + span[3] > b + d {
            span = at;
        }
        if span != at {
            // On the read's own sample grid, so both cuts show the same pixels.
            let on_grid = |v: i32, from: i32| from + (v - from) / step * step;
            let (l, t) = (on_grid(span[0], a), on_grid(span[1], b));
            let w = (span[0] + span[2] - l) / step * step;
            let h = (span[1] + span[3] - t) / step * step;
            span = [l, t, w, h];
        }
        let Some((pixels, size)) = kept.shot.cut(span) else {
            return Ok(false);
        };
        let cut = Cut {
            kind: Still::Screen,
            at,
            span,
            hwnd,
            origin: [origin.left, origin.top],
            small,
            behind: shown,
            wall: 0,
            kept: Some(kept),
            seen: Vec::new(),
            fade: Some(crate::input::feel()),
            over: true,
            scale,
        };
        let check = CHECK.get();
        upload(ui, self, pixels, size, scale / step as f32, cut)?;
        // Nothing was read: the privacy check stays due when it was, however often a list
        // resizes its panel.
        CHECK.set(check);
        let mut sample = self.sample.borrow_mut();
        let Some(p) = sample.as_mut().filter(|p| p.at == at) else {
            return Ok(false);
        };
        // Its life counts from the read, not from this cut.
        p.born = born;
        p._attached = attached(hwnd);
        self.pin(p)?;
        Ok(true)
    }
    /// A cut is still on its way in over, or out from under, this one.
    fn crossing(&self, p: &Picture) -> bool {
        p.arriving.as_ref().is_some_and(|a| !a.finished())
            || (self.fading.borrow().as_ref()).is_some_and(|f| !f.1.finished())
    }
    /// Hold the picture to the screen: however the plate then travels or grows, the plate is a
    /// window onto it. The compositor follows the layers' offsets; nothing runs per frame here.
    // Moves of any layer above count: its layout `Offset` and the translation in its matrix
    // (`effects::shift`, how every surface slides).
    // shortcut: a plate that scales as a whole (an entrance) still takes it along.
    fn pin(&self, p: &mut Picture) -> Result<()> {
        let Some(root) = &self.root else {
            return Ok(());
        };
        let mut chain: Vec<Visual> = vec![root.cast()?];
        while let Some(up) = chain.last().and_then(|v| v.Parent().ok()) {
            chain.push(up.cast()?);
        }
        let mut r = RECT::default();
        // SAFETY: only the owning host's HWND.
        unsafe { GetWindowRect(p.hwnd, &mut r)? };
        let sum = |axis: &str, cell: &str| {
            (0..chain.len())
                .map(|i| format!(" - v{i}.Offset.{axis} - v{i}.TransformMatrix.{cell}"))
                .collect::<String>()
        };
        let c = p.source.Compositor()?;
        let held = c.CreateExpressionAnimationWithExpression(&windows::core::HSTRING::from(
            format!("Vector2(o.X{}, o.Y{})", sum("X", "_41"), sum("Y", "_42")),
        ))?;
        let [x, y, w, h] = p.span;
        held.SetVector2Parameter(
            h!("o"),
            Vector2::new((x - r.left) as f32, (y - r.top) as f32),
        )?;
        for (i, v) in chain.iter().enumerate() {
            held.SetReferenceParameter(&windows::core::HSTRING::from(format!("v{i}")), v)?;
        }
        let size = p.surface.SizeInt32()?;
        p.source.SetStretch(CompositionStretch::None)?;
        p.source.SetHorizontalAlignmentRatio(0.)?;
        p.source.SetVerticalAlignmentRatio(0.)?;
        p.source.SetScale(Vector2::new(
            w as f32 / size.Width.max(1) as f32,
            h as f32 / size.Height.max(1) as f32,
        ))?;
        p.source.StartAnimation(h!("Offset"), &held)?;
        p.pinned = true;
        Ok(())
    }
    /// One look for a picture that is owed: read once what lies behind rests. A guard (the
    /// switch, a game, `allowed`: camera, capture, sharing), a hidden window or a dark screen
    /// ends it, with nothing read. Returns how long until the next look, `None` when nothing is owed.
    pub(super) fn look(
        &self,
        now: Instant,
        shown: impl Fn(HWND) -> bool,
        allowed: impl Fn() -> Option<bool>,
    ) -> Option<Duration> {
        let mut want = self.want.take()?;
        if now >= want.next {
            if !tint::lens_sample() || game_active() || screen_off() || !shown(want.hwnd) {
                self.give_up(want.stale);
                return None;
            }
            match allowed() {
                Some(true) => {
                    let Some(seen) = behind(want.hwnd, want.plate) else {
                        self.give_up(want.stale);
                        return None;
                    };
                    want.next = now + LOOK;
                    if seen != want.seen {
                        want.seen = seen;
                    } else if want.again && self.sample.borrow().is_some() {
                        // The picture of the first read is up: the new one crosses over it,
                        // never up from nothing again.
                        let failed = self.reread(now).is_none();
                        self.give_up(want.stale && failed);
                        return None;
                    } else if self.retake(&want, now, false).is_none() || want.again {
                        self.judge(true);
                        return None;
                    } else if glass_sys::desktop::shuffled_within(300) {
                        // Something may still fly to its place: once more when it has landed.
                        (want.again, want.next) = (true, now + Duration::from_millis(300));
                    } else {
                        self.judge(true);
                        return None;
                    }
                }
                // No current answer yet (a busy PC): nothing is read and the debt stays a
                // moment, or the plate would stay a flat box for as long as it is open.
                None if now.saturating_duration_since(want.since) < EXPECT => {
                    want.next = now + LOOK;
                }
                _ => {
                    self.give_up(want.stale);
                    return None;
                }
            }
        }
        let stale = want.light.is_some() && now.saturating_duration_since(want.since) >= KEEP;
        if stale {
            want.light = None;
        }
        let left = want.next.saturating_duration_since(now);
        self.want.replace(Some(want));
        if stale {
            self.judge(true);
        }
        Some(left)
    }
    /// Read behind our visible plate once and put the picture back.
    fn retake(&self, want: &Want, now: Instant, over: bool) -> Option<()> {
        let group = self.group.as_ref()?;
        let [x, y, w, h] = want.plate;
        let [left, top] = want.seen.0;
        let at = [left + x, top + y, w, h];
        let holds = |taken: &Rc<Taken>| {
            let [a, b, c, d] = taken.shot.rect;
            a <= at[0] && b <= at[1] && a + c >= at[0] + w && b + d >= at[1] + h
        };
        let taken = match SHOT.take().filter(holds) {
            Some(taken) => taken,
            None => {
                // One read for every plate of this window that waits (a list of cards).
                let others = plates_of_thread().into_iter().filter_map(|t| {
                    let other = t.want.borrow();
                    let other = other.as_ref().filter(|o| o.hwnd == want.hwnd)?;
                    let [x, y, w, h] = other.plate;
                    Some([left + x, top + y, w, h])
                });
                let rect = union(others.chain([at]))
                    .filter(|[_, _, w, h]| i64::from(*w) * i64::from(*h) <= 4_194_304)
                    .unwrap_or(at);
                let (rect, step) = room(rect, want.scale, !want.small, want.hwnd);
                let [x, y, w, h] = rect;
                let (sw, sh) = ((w / step).max(2), (h / step).max(2));
                let pixels = {
                    let _out = Excluded::new(want.hwnd)?;
                    capture(x, y, w, h, sw, sh)?
                };
                let mut shot = Shot {
                    rect,
                    step,
                    size: [sw, sh],
                    pixels,
                };
                if !(popups_over(rect, want.hwnd).into_iter()).all(|p| shot.patch(p)) {
                    return None;
                }
                Rc::new(Taken::new(shot))
            }
        };
        // With what lies round it, as at the reveal: a plate that slides shows that.
        let span = (taken.shot).around(at, (SLIDE * want.scale) as i32);
        let (mut pixels, [sw, sh]) = taken.shot.cut(span)?;
        let step = taken.shot.step;
        // Not while a window may still be flying over it.
        let kept = (!glass_sys::desktop::shuffled_within(300)).then(|| taken.clone());
        let front = taken.front;
        let seen_in: Vec<isize> = (taken.over.iter().copied())
            .filter(|h| *h != want.hwnd.0 as isize)
            .collect();
        // For the next plate; `guard_wait` drops it before it sleeps.
        SHOT.replace(Some(taken));
        let (light, range) = bend_plate(
            &mut pixels,
            [sw, sh],
            at,
            span,
            self.root.as_ref()?.Size().ok()?.X,
            self.corner.0,
            want.scale / step as f32,
        );
        redraw(&want.surface, &pixels, [sw, sh]).ok()?;
        // It may have been held to the screen when it left.
        unpin(&want.source).ok()?;
        // It may still be on its way out, or up from the read before.
        if let Some((gone, _)) = self.fading.take() {
            let _ = group.Children().and_then(|v| v.Remove(&gone));
        }
        let before = self.sample.take().map(|p| p.sprite);
        let _ = group.Children().and_then(|v| v.Remove(&want.sprite));
        self.put(&want.sprite).ok()?;
        let motion = crate::input::feel();
        want.sprite.StopAnimation(h!("Opacity")).ok()?;
        // `over`: the picture up stays on top and leaves, the new one is whole under it.
        if let Some(old) = before.filter(|_| over) {
            let layers = group.Children().ok()?;
            layers.Remove(&old).ok()?;
            if !motion.instant {
                layers.InsertAbove(&old, &want.sprite).ok()?;
                let done = fade_out(&old, motion, RESIZE_MS).ok()?;
                self.fading.replace(Some((old, done)));
            }
        }
        let arriving = if motion.instant || over {
            want.sprite.SetOpacity(1.).ok()?;
            None
        } else {
            want.sprite.SetOpacity(0.).ok()?;
            Some(fade(&want.sprite, 1., motion).ok()?)
        };
        self.sample.replace(Some(Picture {
            sprite: want.sprite.clone(),
            look: want.look.clone(),
            kind: Still::Screen,
            at,
            hwnd: want.hwnd,
            origin: want.seen.0,
            small: want.small,
            born: now,
            behind: want.seen.1.clone(),
            over: seen_in,
            wall: 0,
            kept,
            light,
            range,
            front,
            turned: None,
            arriving,
            surface: want.surface.clone(),
            source: want.source.clone(),
            span,
            pinned: false,
            scale: want.scale,
            tries: want.tries + 1,
            _held: Some(GATE.hold()),
            _attached: attached(want.hwnd),
        }));
        if let Some(p) = self.sample.borrow_mut().as_mut() {
            let _ = self.pin(p);
        }
        if want.watched {
            CHECK.set(Some(now + INTERVAL));
            watch();
        }
        // A plate gone solid in a long drag clears with the picture, not before it.
        self.judge(true);
        self.apply(self.t.get()).ok()?;
        let _ = want
            .sprite
            .Compositor()
            .and_then(|c| c.RequestCommitAsync());
        Some(())
    }
}
/// A window lost or got the focus: its title bar is another colour a moment later.
const SETTLE: Duration = Duration::from_millis(300);
fn front() -> isize {
    #[cfg(test)]
    if FAKE.get() {
        return FRONT.get();
    }
    // SAFETY: a borrowed handle, only its number is kept.
    unsafe { GetForegroundWindow() }.0 as isize
}
impl Tune {
    /// The windows behind stand as they did, but the front one is another and one of the two
    /// shows through this pop-up: once that has settled, read once more and cross over.
    fn refocus(&self, now: Instant) {
        let front = front();
        let due = {
            let mut sample = self.sample.borrow_mut();
            let Some(p) = sample
                .as_mut()
                .filter(|p| p.small && p.kind == Still::Screen)
            else {
                return;
            };
            let shows = |w: &Placed| w.0 == front || w.0 == p.front;
            if front == p.front || !p.behind.iter().any(shows) {
                p.turned = None;
                return;
            }
            let due = now.saturating_duration_since(*p.turned.get_or_insert(now)) >= SETTLE;
            if due {
                // Once, whatever comes of it.
                (p.front, p.turned) = (front, None);
            }
            due
        };
        if due
            && tint::lens_sample()
            && !game_active()
            && !screen_off()
            // (A proof or test picture has no watch.)
            && (CHECK.get().is_none() || allowed())
        {
            let _ = self.reread(now);
        }
    }
    /// A new read on a new sprite, faded over the picture up.
    fn reread(&self, now: Instant) -> Option<()> {
        let (graphics, factory) = self.maker.borrow().clone()?;
        let (hwnd, at, scale, small, tries, range) = {
            let sample = self.sample.borrow();
            let p = sample.as_ref()?;
            (p.hwnd, p.at, p.scale, p.small, p.tries, p.range)
        };
        let surface = graphics
            .CreateDrawingSurface(
                windows::Foundation::Size {
                    Width: 2.,
                    Height: 2.,
                },
                windows::Graphics::DirectX::DirectXPixelFormat::B8G8R8A8UIntNormalized,
                windows::Graphics::DirectX::DirectXAlphaMode::Premultiplied,
            )
            .ok()?;
        let group = self.group.as_ref()?;
        let source = group
            .Compositor()
            .ok()?
            .CreateSurfaceBrushWithSurface(&surface)
            .ok()?;
        let brush = factory.CreateBrush().ok()?;
        brush.SetSourceParameter(h!("Source"), &source).ok()?;
        let c = group.Compositor().ok()?;
        let sprite = layer(&c, group, &brush.cast().ok()?, self.mask.as_ref(), 1.).ok()?;
        group.Children().ok()?.Remove(&sprite).ok()?;
        self.bind(&sprite).ok()?;
        let mut r = RECT::default();
        // SAFETY: only the owning host's HWND.
        unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
        let plate = [at[0] - r.left, at[1] - r.top, at[2], at[3]];
        let want = Want {
            sprite,
            look: brush.Properties().ok()?,
            surface,
            source,
            small,
            hwnd,
            scale,
            plate,
            light: Some(range),
            since: now,
            next: now,
            seen: behind(hwnd, plate)?,
            again: false,
            stale: false,
            tries,
            watched: CHECK.get().is_some(),
        };
        self.retake(&want, now, true)
    }
}
/// Every window shown over `rect` that a read of it holds: Glass's own too, which `stacked_at`
/// leaves out. A pop-up of ours, and a host on its way out (`Host::out_of_reads`), carries the
/// pop-up mark and is patched out of the read instead (`popups_over`).
fn windows_in(rect: RECT) -> Vec<isize> {
    #[cfg(test)]
    if FAKE.get() {
        return UNDER.with_borrow(Clone::clone);
    }
    struct Find(RECT, Vec<isize>);
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: `Find` outlives the synchronous enumeration; the rest are queries.
        unsafe {
            let f = &mut *(data.0 as *mut Find);
            let mut r = RECT::default();
            if on_screen(hwnd)
                && GetPropW(hwnd, POPUP).is_invalid()
                && GetWindowRect(hwnd, &mut r).is_ok()
                && r.left < f.0.right
                && f.0.left < r.right
                && r.top < f.0.bottom
                && f.0.top < r.bottom
            {
                f.1.push(hwnd.0 as isize);
            }
            true.into()
        }
    }
    let mut find = Find(rect, Vec::new());
    // SAFETY: a plain callback on a local value that outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM((&raw mut find) as isize)) };
    find.1
}
/// Hidden, destroyed or cloaked since.
fn gone(hwnd: isize) -> bool {
    #[cfg(test)]
    if FAKE.get() {
        return GONE.with_borrow(|g| g.contains(&hwnd));
    }
    !on_screen(HWND(hwnd as *mut _))
}
impl Tune {
    /// A Glass window that was in the read has gone: the picture still shows it, so it is read
    /// again at once. (Another app's window is in `behind`: `outdated` sees to it, once its
    /// closing animation is over.)
    fn reread_left(&self, now: Instant) {
        let left = {
            let mut sample = self.sample.borrow_mut();
            let Some(p) = sample.as_mut().filter(|p| p.kind == Still::Screen) else {
                return;
            };
            let behind = &p.behind;
            let before = p.over.len();
            // Once each, whatever comes of the read.
            p.over
                .retain(|&h| behind.iter().any(|w| w.0 == h) || !gone(h));
            p.over.len() != before
        };
        if !left {
            return;
        }
        let may = tint::lens_sample()
            && !game_active()
            && !screen_off()
            // (A proof or test picture has no watch.)
            && (CHECK.get().is_none() || allowed());
        if !may || self.reread(now).is_none() {
            self.fade_sample(crate::input::feel());
        }
    }
}
/// A window that a picture on this thread holds was hidden, destroyed or cloaked: wake now,
/// not at the next check.
unsafe extern "system" fn left(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != 0 || child != 0 {
        return;
    }
    let h = hwnd.0 as isize;
    let held = |t: Rc<Tune>| {
        t.sample.try_borrow().is_ok_and(|s| {
            (s.as_ref()).is_some_and(|p| p.over.contains(&h) || p.behind.iter().any(|w| w.0 == h))
        })
    };
    PLATES.with(|p| {
        if p.try_borrow()
            .is_ok_and(|p| p.iter().filter_map(Weak::upgrade).any(held))
        {
            LEFT.set(true);
        }
    });
}
/// The events for `left`, this process's own windows included.
struct Leaving([HWINEVENTHOOK; 3]);
impl Leaving {
    fn watch() -> Self {
        let hook = |first, last| {
            // SAFETY: an out-of-context callback on this thread; unhooked in `drop`.
            unsafe { SetWinEventHook(first, last, None, Some(left), 0, 0, WINEVENT_OUTOFCONTEXT) }
        };
        Self([
            // (One range for both would also wake on every SHOW in the system.)
            hook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
            hook(EVENT_OBJECT_HIDE, EVENT_OBJECT_HIDE),
            hook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CLOAKED),
        ])
    }
}
impl Drop for Leaving {
    fn drop(&mut self) {
        for h in self.0.into_iter().filter(|h| !h.is_invalid()) {
            // SAFETY: set above on this thread.
            let _ = unsafe { UnhookWinEvent(h) };
        }
    }
}
fn watch() {
    if LEAVING.with_borrow(Option::is_none) {
        LEAVING.set(Some(Leaving::watch()));
    }
    if WATCH.with_borrow(Option::is_none) {
        WATCH.set(WindowEvents::watch_stacking().ok().map(|w| {
            let seen = w.stacking();
            (w, seen)
        }));
    }
}
thread_local! {
    /// Events that put another picture behind a window, only while a screen picture is up.
    static WATCH: RefCell<Option<(WindowEvents, u64)>> = const { RefCell::new(None) };
    static LEAVING: RefCell<Option<Leaving>> = const { RefCell::new(None) };
    static LEFT: Cell<bool> = const { Cell::new(false) };
}
/// Whether the windows behind a plate are still the ones its picture shows: `front` lies in
/// front of it now and hides nothing, `behind` is what shows through.
fn unchanged(shown: &[Placed], front: &[isize], behind: &[Placed]) -> bool {
    (shown.iter().filter(|w| !front.contains(&w.0))).eq(behind)
}
#[test]
fn a_picture_is_old_once_what_is_behind_it_changed() {
    let (a, b) = ((1, [0, 0, 800, 600]), (2, [0, 0, 1920, 1080]));
    assert!(unchanged(&[a, b], &[], &[a, b]));
    assert!(!unchanged(&[a, b], &[], &[b, a]), "raised");
    assert!(!unchanged(&[a, b], &[], &[b]), "minimised");
    assert!(
        !unchanged(&[a, b], &[], &[(1, [9, 0, 809, 600]), b]),
        "moved"
    );
    assert!(!unchanged(&[b], &[], &[a, b]), "a new window");
    // A window that lies in front of the plate (a topmost one was in the picture) is no news.
    assert!(unchanged(&[a, b], &[1], &[b]));
    assert!(unchanged(&[], &[7], &[]));
}
/// The windows a picture shows behind `at`, when what lies there now is still them.
fn same_behind(p: &Picture, [x, y, w, h]: [i32; 4]) -> Option<Vec<Placed>> {
    let rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let read = p.kept.as_ref().map_or(&p.behind, |k| &k.behind);
    let shown: Vec<Placed> = (read.iter())
        .filter(|(_, [l, t, r, b])| *l < rect.right && x < *r && *t < rect.bottom && y < *b)
        .copied()
        .collect();
    let (front, behind) = stacked(rect, Some(p.hwnd));
    unchanged(&shown, &front, &behind).then_some(shown)
}
fn outdated(p: &Picture) -> bool {
    let [x, y, w, h] = p.at;
    let rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    if p.small && p.born.elapsed() >= LIFE {
        return true;
    }
    let mut now = RECT::default();
    // SAFETY: only the owning host's HWND.
    if unsafe { GetWindowRect(p.hwnd, &mut now) }.is_err() || [now.left, now.top] != p.origin {
        return true;
    }
    let (front, behind) = glass_sys::desktop::stacked_at(rect, Some(p.hwnd));
    !unchanged(&p.behind, &front, &behind)
}
/// Check retained surfaces even when the menu thread would otherwise sleep.
pub(crate) fn guard_wait(timeout: Duration) -> Duration {
    let mut timeout = guard_stills(timeout);
    // Only while a picture is owed: otherwise this adds no wake.
    for t in plates_of_thread() {
        let fresh = || {
            demand();
            GATE.wait_current(Duration::from_millis(16));
            GATE.answered().then(allowed)
        };
        if let Some(next) = t.look(Instant::now(), on_screen, fresh) {
            timeout = timeout.min(next);
        }
    }
    SHOT.take();
    timeout
}
fn plates_of_thread() -> Vec<Rc<Tune>> {
    PLATES.with_borrow(|p| p.iter().filter_map(Weak::upgrade).collect())
}
fn guard_stills(timeout: Duration) -> Duration {
    SHOT.take();
    let plates = plates_of_thread();
    let mut screen = Vec::new();
    for t in &plates {
        if t.sample.borrow().is_some() || t.fading.borrow().is_some() {
            t.land();
        }
        let kind = t.sample.borrow().as_ref().map(|p| p.kind);
        if kind == Some(Still::Screen) {
            screen.push(t);
        } else if kind.is_some() && !tint::lens_sample() {
            t.clear_sample();
        }
    }
    // A wallpaper picture needs no guard: nothing below runs, nothing ticks.
    if screen.is_empty() {
        CHECK.set(None);
        WATCH.take();
        LEAVING.take();
        return timeout;
    }
    // A proof host's picture came from no screen: no watch was set.
    let Some(next) = CHECK.get() else {
        return timeout;
    };
    let due = Instant::now() >= next;
    let stirred = LEFT.replace(false)
        | WATCH.with_borrow_mut(|w| {
            w.as_mut()
                .is_some_and(|(events, seen)| std::mem::replace(seen, events.stacking()) != *seen)
        });
    if !tint::lens_sample() || due {
        if !allowed() {
            CHECK.set(None);
            WATCH.take();
            LEAVING.take();
            for t in screen {
                t.clear_sample();
            }
            return timeout;
        }
        CHECK.set(Some(Instant::now() + INTERVAL));
    }
    if due || stirred {
        for t in screen {
            t.reread_left(Instant::now());
            let state = (t.sample.borrow().as_ref())
                .map(|p| (on_screen(p.hwnd), outdated(p), p.hwnd, p.origin, p.at));
            match state {
                Some((false, ..)) => t.clear_sample(),
                Some((true, true, hwnd, origin, [x, y, w, h])) => {
                    // The plate moved with its window, if that is what changed.
                    let mut r = RECT::default();
                    // SAFETY: only the owning host's HWND.
                    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
                    let at = [x + r.left - origin[0], y + r.top - origin[1], w, h];
                    t.outdate(at, Instant::now(), crate::input::feel(), false);
                }
                Some((true, false, ..)) => t.refocus(Instant::now()),
                _ => {}
            }
        }
    }
    // A wake just before the deadline must not restart the whole interval.
    CHECK.get().map_or(timeout, |deadline| {
        timeout.min(deadline.saturating_duration_since(Instant::now()))
    })
}
// Poll slow Windows capture flags off the animation thread. A missing,
// stale or failed check never grants a read. The worker sleeps with no timeout
// while no sample is up and none is expected.
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
struct Clearance {
    checked: (Instant, bool),
    games: Vec<String>,
}
#[derive(Default)]
struct Privacy {
    checked: Option<(Instant, bool)>,
    games: Vec<String>,
    /// Samples on screen now.
    held: usize,
    /// A panel said it is about to take one.
    expected: Option<Instant>,
}
impl Privacy {
    fn needed(&self, now: Instant) -> bool {
        self.held > 0 || self.expected.is_some_and(|until| now < until)
    }
}
const EXPECT: Duration = Duration::from_secs(2);
struct Gate {
    state: Mutex<Privacy>,
    wake: Condvar,
}
impl Gate {
    const fn new() -> Self {
        Self {
            state: Mutex::new(Privacy {
                checked: None,
                games: Vec::new(),
                held: 0,
                expected: None,
            }),
            wake: Condvar::new(),
        }
    }
    fn lock(&self) -> Option<MutexGuard<'_, Privacy>> {
        self.state.lock().ok()
    }
    /// The worker's sleep: until a sample is held or expected.
    fn rest(&self) -> Option<()> {
        self.wake
            .wait_while(self.lock()?, |s| !s.needed(Instant::now()))
            .ok()
            .map(drop)
    }
    fn demand(&self) {
        if let Some(mut state) = self.lock() {
            state.expected = Some(Instant::now() + EXPECT);
        }
        self.wake.notify_all();
    }
    fn hold(&'static self) -> Held {
        if let Some(mut state) = self.lock() {
            state.held += 1;
        }
        self.wake.notify_all();
        Held(self)
    }
    /// Wait at most `max` for a check young enough to count, whatever it says.
    fn wait_current(&self, max: Duration) {
        if let Some(state) = self.lock() {
            let _ = self.wake.wait_timeout_while(state, max, |s| {
                s.checked
                    .is_none_or(|(time, _)| time.elapsed() >= INTERVAL * 2)
            });
        }
    }
    /// There is a check young enough to count, whatever it says.
    fn answered(&self) -> bool {
        self.state.try_lock().is_ok_and(|s| {
            s.checked
                .is_some_and(|(time, _)| time.elapsed() < INTERVAL * 2)
        })
    }
    fn publish(&self, value: Option<Clearance>) {
        if let Some(mut state) = self.lock() {
            state.checked = value.as_ref().map(|v| v.checked);
            if let Some(v) = value {
                state.games = v.games;
            }
        }
        self.wake.notify_all();
    }
}
static GATE: Gate = Gate::new();
/// One sample on screen, for as long as it lives.
pub(super) struct Held(&'static Gate);
impl Drop for Held {
    fn drop(&mut self) {
        if let Some(mut state) = self.0.lock() {
            state.held = state.held.saturating_sub(1);
        }
    }
}
thread_local! {
    static FULLSCREEN: RefCell<glass_sys::desktop::Fullscreen> = RefCell::default();
}
// A failed subscription must deny sampling, but should not disable the
// lens for the rest of the session after a transient Windows failure.
fn retry_due(last_failure: Option<Instant>, now: Instant) -> bool {
    last_failure.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(30))
}
#[test]
fn lens_watch_backoff_is_bounded() {
    let now = Instant::now();
    assert!(retry_due(None, now));
    assert!(!retry_due(Some(now), now + INTERVAL));
    assert!(retry_due(Some(now), now + Duration::from_secs(30)));
}
/// A big panel is opening: start checking.
pub(crate) fn demand() {
    if tint::lens_sample() {
        warm();
        GATE.demand();
    }
}
pub(crate) fn warm() {
    if !tint::lens_sample() {
        return;
    }
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("lens-privacy".into())
            .spawn(|| {
                let Ok(_com) = glass_sys::status::Worker::new() else {
                    return;
                };
                // Subscribed before the first demand: the camera's first report has to have
                // arrived by then.
                let mut watch = glass_sys::pilot_data::CameraWatch::subscribe().ok();
                let mut failed = watch.is_none().then(Instant::now);
                let mut games = Vec::new();
                let mut consent = Consent::new();
                loop {
                    if GATE.rest().is_none() {
                        return;
                    }
                    let enabled = tint::lens_sample();
                    let blocked = enabled && game_up(&games);
                    if !enabled {
                        watch = None;
                        failed = None;
                    } else if !blocked && watch.is_none() && retry_due(failed, Instant::now()) {
                        watch = glass_sys::pilot_data::CameraWatch::subscribe().ok();
                        failed = watch.is_none().then(Instant::now);
                    }
                    // Without a subscription there is nothing to wait for: refuse now.
                    let reported = watch.as_ref().is_none_or(|w| w.reported());
                    let (value, rest) = turn(enabled, blocked, reported, &games, || {
                        let camera_clear = watch.as_ref().is_some_and(|s| s.idle());
                        let settings = glass_sys::settings_text();
                        Clearance {
                            checked: (
                                Instant::now(),
                                camera_clear
                                    && tint::saved_lens_consent(&settings)
                                    && !consent.in_use(glass_sys::pilot_data::capture_in_use),
                            ),
                            games: glass_sys::desktop::manual_games(&settings),
                        }
                    });
                    if let Some(value) = &value {
                        games.clone_from(&value.games);
                    }
                    GATE.publish(value);
                    let Some(state) = GATE.lock() else {
                        return;
                    };
                    let _ = GATE.wake.wait_timeout(state, rest);
                }
            });
    });
}
/// `capture_in_use` walks every app's entry in Windows' consent store, some milliseconds of it.
/// Windows signals any change under there, so it is walked again only then. Without that signal
/// every check walks it.
struct Consent {
    keys: Vec<HKEY>,
    changed: HANDLE,
    last: Option<bool>,
}
impl Consent {
    fn new() -> Self {
        let store = windows::core::w!(
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore"
        );
        let mut keys: Vec<HKEY> = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .filter_map(|root| {
                let mut key = HKEY::default();
                // SAFETY: a valid root and a terminated name, asked only for notifications.
                let opened = unsafe { RegOpenKeyExW(root, store, None, KEY_NOTIFY, &mut key) };
                opened.is_ok().then_some(key)
            })
            .collect();
        if keys.len() < 2 {
            keys.drain(..).for_each(|k| {
                // SAFETY: opened above, closed once.
                let _ = unsafe { RegCloseKey(k) };
            });
        }
        // SAFETY: an unnamed auto-reset event of our own.
        let changed = unsafe { CreateEventW(None, false, false, None) }.unwrap_or_default();
        Self {
            keys,
            changed,
            last: None,
        }
    }
    fn in_use(&mut self, read: impl FnOnce() -> bool) -> bool {
        // SAFETY: our own event, only polled.
        let changed = unsafe { WaitForSingleObject(self.changed, 0) } == WAIT_OBJECT_0;
        if !changed && let Some(last) = self.last {
            return last;
        }
        // Armed before the walk: a change during it is signalled again.
        let armed = !self.keys.is_empty()
            && self.keys.iter().all(|key| {
                let what = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
                // SAFETY: the key and the event live as long as `self`.
                unsafe { RegNotifyChangeKeyValue(*key, true, what, Some(self.changed), true) }
                    .is_ok()
            });
        let now = read();
        self.last = armed.then_some(now);
        now
    }
}
impl Drop for Consent {
    fn drop(&mut self) {
        // SAFETY: opened in `new`, each closed once; the keys first.
        unsafe {
            for key in self.keys.drain(..) {
                let _ = RegCloseKey(key);
            }
            let _ = CloseHandle(self.changed);
        }
    }
}
#[test]
fn the_consent_store_is_walked_again_only_after_it_changed() {
    let mut c = Consent::new();
    let walks = Cell::new(0);
    let walk = || {
        walks.set(walks.get() + 1);
        false
    };
    assert!(!c.in_use(walk) && !c.in_use(walk) && !c.in_use(walk));
    assert_eq!(walks.get(), 1, "nothing changed");
    // SAFETY: our own event, as Windows would signal it.
    unsafe { SetEvent(c.changed).expect("signalled") };
    assert!(c.in_use(|| true), "the new answer");
    assert!(c.in_use(walk) && walks.get() == 1);
    // Without the signal every check walks.
    c.last = None;
    c.keys.drain(..).for_each(|k| {
        // SAFETY: opened by `new`, closed once.
        let _ = unsafe { RegCloseKey(k) };
    });
    assert!(!c.in_use(walk) && !c.in_use(walk));
    assert_eq!(walks.get(), 3);
}
/// A game holds the screen, or Windows cannot say.
fn game_up(games: &[String]) -> bool {
    glass_sys::desktop::game_foreground_with(games)
        || FULLSCREEN.with_borrow_mut(|guard| guard.active(games).unwrap_or(true))
}
/// One turn of the privacy worker: what to publish, and how long to sleep.
fn turn(
    enabled: bool,
    blocked: bool,
    reported: bool,
    games: &[String],
    read: impl FnOnce() -> Clearance,
) -> (Option<Clearance>, Duration) {
    if !enabled {
        (None, Duration::from_secs(1))
    } else if blocked {
        // In a game sampling is refused anyway: publish that and read nothing.
        let no = Clearance {
            checked: (Instant::now(), false),
            games: games.to_vec(),
        };
        (Some(no), Duration::from_secs(2))
    } else if !reported {
        // Moments after subscribing. No answer yet, so `wait_current` keeps waiting (briefly,
        // and only while a sample is expected).
        (None, Duration::from_millis(10))
    } else {
        (Some(read()), INTERVAL)
    }
}
#[test]
fn lens_watch_rests_in_games() {
    let games = ["Demo.exe".to_string()];
    let (value, rest) = turn(true, true, true, &games, || panic!("nothing is read"));
    let value = value.expect("a published refusal");
    assert!(!value.checked.1 && value.games == games);
    assert!(rest >= Duration::from_secs(1));
    assert_eq!(
        turn(false, false, true, &games, || panic!("off")).1,
        Duration::from_secs(1)
    );
    let read = || Clearance {
        checked: (Instant::now(), true),
        games: Vec::new(),
    };
    let (value, rest) = turn(true, false, true, &games, read);
    assert!(value.is_some_and(|v| v.checked.1));
    assert_eq!(rest, INTERVAL);
    // The camera has not reported yet: no answer, so an opening panel keeps waiting.
    let (value, rest) = turn(true, false, false, &games, || panic!("too early"));
    assert!(value.is_none() && rest < Duration::from_millis(40));
}
fn fresh(check: Option<(Instant, bool)>) -> bool {
    check.is_some_and(|(time, clear)| clear && time.elapsed() < INTERVAL * 2)
}
#[test]
fn lens_sample_fails_closed_without_recent_clearance() {
    assert!(!fresh(None));
    assert!(!fresh(Some((Instant::now(), false))));
    assert!(!fresh(Some((
        Instant::now() - Duration::from_secs(1),
        true
    ))));
    assert!(fresh(Some((Instant::now(), true))));
}
#[test]
fn the_watch_rests_with_nothing_held_and_wakes_on_demand() {
    static G: Gate = Gate::new();
    let (tx, rx) = std::sync::mpsc::channel();
    let waiting = std::thread::spawn(move || {
        G.rest();
        let _ = tx.send(());
    });
    assert!(rx.recv_timeout(Duration::from_millis(80)).is_err(), "idle");
    G.demand();
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "woken");
    waiting.join().expect("watch");
    let now = Instant::now();
    let needed = |at| G.lock().is_some_and(|s| s.needed(at));
    assert!(needed(now) && !needed(now + EXPECT * 2), "a demand expires");
    let held = G.hold();
    assert!(needed(now + EXPECT * 2), "a sample on screen is watched");
    drop(held);
    assert!(!needed(now + EXPECT * 2));
}
#[test]
fn a_stale_check_is_waited_for_briefly_then_fails_closed() {
    static G: Gate = Gate::new();
    let checked = || G.lock().and_then(|s| s.checked);
    let start = Instant::now();
    G.wait_current(Duration::from_millis(40));
    assert!(start.elapsed() >= Duration::from_millis(35) && !fresh(checked()));
    // A current refusal is an answer: no waiting.
    G.publish(Some(Clearance {
        checked: (Instant::now(), false),
        games: Vec::new(),
    }));
    let start = Instant::now();
    G.wait_current(Duration::from_secs(5));
    assert!(start.elapsed() < Duration::from_secs(1) && !fresh(checked()));
}
fn allowed() -> bool {
    tint::lens_sample()
        // SAFETY: read-only check. Refuse if Windows cannot identify a foreground window.
        && !unsafe {GetForegroundWindow()}.is_invalid()
        && GATE.state.try_lock().is_ok_and(|v| fresh(v.checked) && !game_up(&v.games))
        && !glass_sys::desktop::capture_overlay() && !glass_sys::notifications::sharing()
        // SAFETY: read-only remote session indicator.
        && unsafe {GetSystemMetrics(SM_REMOTESESSION)}==0
}

// This crate's tests never read the screen: `capture` hands out made-up pixels or
// nothing, unless an ignored live test is run with GLASS_LIVE_LENS set.
#[cfg(test)]
thread_local! {
    static GRABS: Cell<u32> = const { Cell::new(0) };
    static FAKE: Cell<bool> = const { Cell::new(false) };
    /// The front window while the pixels are made up.
    static FRONT: Cell<isize> = const { Cell::new(0) };
    /// Made-up pixels with a white column at these screen x.
    static STRIPE: Cell<Option<[i32; 2]>> = const { Cell::new(None) };
    /// The pop-ups on screen while the pixels are made up.
    static OVER: RefCell<Vec<[i32; 4]>> = const { RefCell::new(Vec::new()) };
    /// The windows in a made-up read, and those of them that have gone since.
    static UNDER: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    static GONE: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    /// Hidden test hosts count as on screen.
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    /// The display is off.
    static DARK: Cell<bool> = const { Cell::new(false) };
}
#[cfg(not(test))]
use glass_sys::screen::off as screen_off;
#[cfg(test)]
fn screen_off() -> bool {
    DARK.get()
}
fn capture(x: i32, y: i32, w: i32, h: i32, sw: i32, sh: i32) -> Option<Vec<u8>> {
    #[cfg(test)]
    {
        GRABS.set(GRABS.get() + 1);
        if FAKE.get() {
            let Some([l, r]) = STRIPE.get() else {
                return Some(vec![128; (sw * sh * 4) as usize]);
            };
            let grey = |i: i32| {
                if (l..r).contains(&(x + i * w / sw)) {
                    255
                } else {
                    40
                }
            };
            return Some((0..sh * sw).flat_map(|i| [grey(i % sw); 4]).collect());
        }
        std::env::var_os("GLASS_LIVE_LENS")?;
    }
    if !allowed() {
        return None;
    }
    // SAFETY: owned top-down 32-bit DIB, with dimensions checked by prepare.
    // Restore the selected bitmap before destruction on every branch.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let result = read_dc(screen, [x, y, w, h], [sw, sh]);
        ReleaseDC(None, screen);
        result
    }
}
fn read_dc(screen: HDC, [x, y, w, h]: [i32; 4], [sw, sh]: [i32; 2]) -> Option<Vec<u8>> {
    if sw < 2 || sh < 2 || sw.checked_mul(sh)? > 1_048_576 || w < sw || h < sh {
        return None;
    }
    // SAFETY: bounded top-down 32-bit DIB. The source DC remains borrowed.
    unsafe {
        let mem = CreateCompatibleDC(Some(screen));
        let result = (|| {
            if mem.is_invalid() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: sw,
                    biHeight: -sh,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp =
                CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(mem, bmp.into());
            let mut out = None;
            if !old.is_invalid() {
                if !bits.is_null()
                    && SetStretchBltMode(mem, HALFTONE) != 0
                    && StretchBlt(mem, 0, 0, sw, sh, Some(screen), x, y, w, h, SRCCOPY).as_bool()
                    && GdiFlush().as_bool()
                {
                    let data =
                        std::slice::from_raw_parts_mut(bits.cast::<u8>(), (sw * sh * 4) as usize);
                    out = Some(data.to_vec());
                    data.fill(0);
                }
                SelectObject(mem, old);
            }
            let _ = DeleteObject(bmp.into());
            out
        })();
        if !mem.is_invalid() {
            let _ = DeleteDC(mem);
        }
        result
    }
}
/// The outermost glass plates of a tree and where they lie in it (DIP).
fn plates<'a, 'b>(
    tree: &'a Node,
    lights: &'b HashMap<usize, Lighting>,
) -> Vec<(&'a Node, &'b Rc<Tune>, [u32; 2])> {
    fn walk<'a, 'b>(
        n: &'a Node,
        [x, y]: [u32; 2],
        index: &mut usize,
        inside: bool,
        lights: &'b HashMap<usize, Lighting>,
        out: &mut Vec<(&'a Node, &'b Rc<Tune>, [u32; 2])>,
    ) {
        let (id, at) = (n.id(*index), [x + n.x, y + n.y]);
        *index += 1;
        let plate = n.material.is_some();
        if plate
            && !inside
            && let Some(t) = lights.get(&id).and_then(|l| l.tune.as_ref())
        {
            out.push((n, t, at));
        }
        for child in &n.children {
            walk(child, at, index, inside || plate, lights, out);
        }
    }
    let mut out = Vec::new();
    walk(tree, [0, 0], &mut 0, false, lights, &mut out);
    out
}
/// The plate's rectangle in physical pixels, from the host's content origin.
fn bounds(node: &Node, [x, y]: [u32; 2], s: f32) -> [i32; 4] {
    [x, y, node.width, node.height].map(|v| (v as f32 * s).round() as i32)
}
/// Every plate that can carry a picture, with its rectangle on the screen.
pub(super) fn placed<'b>(
    hwnd: HWND,
    tree: &Node,
    lights: &'b HashMap<usize, Lighting>,
    s: f32,
    margin: i32,
) -> Vec<(&'b Rc<Tune>, [i32; 4])> {
    let mut r = RECT::default();
    // SAFETY: only the owning host's HWND.
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
        return Vec::new();
    }
    plates(tree, lights)
        .into_iter()
        .filter(|(_, t, _)| {
            t.body.is_some()
                && (t.root.as_ref().and_then(|v| v.Size().ok())).is_some_and(|v| plate_fits(v, s))
        })
        .map(|(node, t, at)| {
            let [x, y, w, h] = bounds(node, at, s);
            (t, [r.left + margin + x, r.top + margin + y, w, h])
        })
        // Inside the window, or it is rows scrolled out of sight.
        .filter(|(_, [x, y, w, h])| *w >= 2 && *h >= 2 && x + w <= r.right && y + h <= r.bottom)
        .collect()
}
fn union(rects: impl Iterator<Item = [i32; 4]>) -> Option<[i32; 4]> {
    rects.reduce(|[ax, ay, aw, ah], [bx, by, bw, bh]| {
        let (x, y) = (ax.min(bx), ay.min(by));
        [x, y, (ax + aw).max(bx + bw) - x, (ay + ah).max(by + bh) - y]
    })
}
/// The step and the sample size of a read: every device pixel for a small one (thin lines
/// behind stay sharp), one per DIP for a big one.
fn reduced(w: i32, h: i32, s: f32) -> (i32, i32, i32) {
    let step = if i64::from(w) * i64::from(h) <= 400_000 {
        1
    } else {
        (s.round() as i32).max(2)
    };
    (step, (w / step).max(2), (h / step).max(2))
}
/// Packed BGRA of a screen rectangle.
pub(super) struct Shot {
    rect: [i32; 4],
    step: i32,
    size: [i32; 2],
    pixels: Vec<u8>,
}
impl Shot {
    /// Every pixel of `rect`.
    pub(super) fn whole(rect: [i32; 4], pixels: Vec<u8>) -> Self {
        Self {
            rect,
            step: 1,
            size: [rect[2], rect[3]],
            pixels,
        }
    }
    /// The part of it a plate covers.
    pub(super) fn cut(&self, [x, y, w, h]: [i32; 4]) -> Option<(Vec<u8>, [i32; 2])> {
        let [sw, sh] = self.size;
        let (x, y) = (
            (x - self.rect[0]) / self.step,
            (y - self.rect[1]) / self.step,
        );
        let (w, h) = (
            (w / self.step).max(2).min(sw - x),
            (h / self.step).max(2).min(sh - y),
        );
        if x < 0 || y < 0 || w < 2 || h < 2 {
            return None;
        }
        let row = |j: i32| ((y + j) * sw + x) as usize * 4;
        let out = (0..h).flat_map(|j| &self.pixels[row(j)..row(j) + w as usize * 4]);
        Some((out.copied().collect(), [w, h]))
    }
    /// The plate and what was read around it, up to `spare`: a plate that slides shows that.
    fn around(&self, plate: [i32; 4], spare: i32) -> [i32; 4] {
        let [x, y, w, h] = self.rect;
        widen(plate, [x, y, x + w, y + h], spare, self.step)
    }
    /// Another pop-up of ours lay over `[l, t, r, b]` (screen pixels) when this was read: what
    /// lies beside it is mirrored in, so it is not baked into the rim. False: too much is hidden.
    // shortcut: a stand-in for the real picture there, exact once the old pop-up can be left
    // out of a read.
    fn patch(&mut self, [l, t, r, b]: [i32; 4]) -> bool {
        let [w, h] = self.size;
        let [x, y, _, _] = self.rect;
        let step = self.step;
        let (l, t) = (((l - x) / step).max(0), ((t - y) / step).max(0));
        let (r, b) = (((r - x) / step + 1).min(w), ((b - y) / step + 1).min(h));
        if l >= r || t >= b {
            return true;
        }
        if (r - l) * (b - t) * 2 > w * h {
            return false;
        }
        // Away from the hole there and back, however deep it is.
        let mirror = |deep: i32, free: i32| {
            let m = deep % (2 * free);
            m.min(2 * free - 1 - m)
        };
        let free = [l, w - r, t, h - b];
        let side = (0..4).max_by_key(|&i| free[i]).unwrap_or(0);
        for j in t..b {
            for i in l..r {
                let (i0, j0) = match side {
                    0 => (l - 1 - mirror(i - l, free[0]), j),
                    1 => (r + mirror(r - 1 - i, free[1]), j),
                    2 => (i, t - 1 - mirror(j - t, free[2])),
                    _ => (i, b + mirror(b - 1 - j, free[3])),
                };
                let from = (j0 * w + i0) as usize * 4;
                let to = (j * w + i) as usize * 4;
                self.pixels.copy_within(from..from + 4, to);
            }
        }
        true
    }
}
#[test]
fn an_older_pop_up_is_not_in_the_picture() {
    // A tip (9) over the top middle of a card: what is under it comes back up.
    let mut shot = Shot {
        rect: [10, 20, 8, 6],
        step: 1,
        size: [8, 6],
        pixels: (0..6u8)
            .flat_map(|j| (0..8u8).map(move |i| (i, j)))
            .flat_map(|(i, j)| [if (2..6).contains(&i) && j < 2 { 9 } else { j }; 4])
            .collect(),
    };
    assert!(shot.patch([12, 0, 15, 21]));
    let row = |s: &Shot, j: usize| {
        s.pixels[j * 32..][..32]
            .iter()
            .step_by(4)
            .copied()
            .collect()
    };
    let (top, second): (Vec<u8>, Vec<u8>) = (row(&shot, 0), row(&shot, 1));
    assert_eq!(top, [0, 0, 3, 3, 3, 3, 0, 0]);
    assert_eq!(second, [1, 1, 2, 2, 2, 2, 1, 1]);
    let before = shot.pixels.clone();
    assert!(
        shot.patch([18, 20, 30, 40]) && shot.patch([0, 0, 9, 90]),
        "beside it"
    );
    assert_eq!(shot.pixels, before);
    assert!(!shot.patch([0, 0, 90, 90]), "all of it hidden: no picture");
}
#[test]
fn a_shot_is_cut_per_plate() {
    let pixels: Vec<u8> = (0..60u8).flat_map(|i| [i; 4]).collect();
    let shot = Shot {
        rect: [100, 200, 20, 12],
        step: 2,
        size: [10, 6],
        pixels,
    };
    let (cut, size) = shot.cut([104, 204, 6, 4]).expect("inside");
    assert_eq!(size, [3, 2]);
    assert_eq!(
        cut.iter().step_by(4).copied().collect::<Vec<_>>(),
        [22, 23, 24, 32, 33, 34]
    );
    assert!(shot.cut([90, 200, 6, 4]).is_none());
    assert_eq!(
        union([[0, 0, 4, 4], [10, 2, 5, 9]].into_iter()),
        Some([0, 0, 15, 11])
    );
    assert_eq!(reduced(800, 500, 2.), (1, 800, 500));
    assert_eq!(reduced(1000, 800, 2.), (2, 500, 400));
}
/// How far a picture reaches past its plate, in DIP: further than any surface slides while seen.
const SLIDE: f32 = 64.;
/// `plate` with up to `spare` of `[l, t, r, b]` round it, in whole steps.
fn widen([x, y, w, h]: [i32; 4], [l, t, r, b]: [i32; 4], spare: i32, step: i32) -> [i32; 4] {
    let take = |room: i32| room.clamp(0, spare) / step * step;
    let (left, top) = (take(x - l), take(y - t));
    let (right, bottom) = (take(r - x - w), take(b - y - h));
    if [left, top, right, bottom] == [0; 4] {
        return [x, y, w, h];
    }
    let whole = |v: i32| v / step * step;
    [
        x - left,
        y - top,
        left + whole(w) + right,
        top + whole(h) + bottom,
    ]
}
/// The mean brightness of the darkest and of the brightest block of an 8 x 8 grid over packed
/// BGRA: over a background half dark, half light the mean says nothing about either half.
pub(super) fn spread(pixels: &[u8], w: usize, h: usize) -> [f32; 2] {
    let mut range = [1f32, 0.];
    let (columns, rows) = (w.min(8), h.min(8));
    let mut block = Vec::new();
    for j in 0..rows {
        for i in 0..columns {
            block.clear();
            for y in j * h / rows..(j + 1) * h / rows {
                let row = y * w;
                block.extend_from_slice(
                    &pixels[(row + i * w / columns) * 4..(row + (i + 1) * w / columns) * 4],
                );
            }
            let v = brightness(&block);
            range = [range[0].min(v), range[1].max(v)];
        }
    }
    range
}
/// Mean brightness (0..1, as the eye steps it) of packed BGRA.
pub(super) fn brightness(pixels: &[u8]) -> f32 {
    let mut sum = [0u64; 3];
    let pixels = pixels.as_chunks::<4>().0;
    for p in pixels {
        for (s, v) in sum.iter_mut().zip(p) {
            *s += u64::from(*v);
        }
    }
    let [b, g, r] = sum.map(|v| v as f32 / (pixels.len().max(1) as f32 * 255.));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
thread_local! {
    /// What `tone_at` read a moment ago, for the picture of the same open: one read, not two.
    /// Gone at the next wait.
    static SHOT: RefCell<Option<Rc<Taken>>> = const { RefCell::new(None) };
}
/// Mean brightness of the screen under `rect` before a hidden surface shows there; `None` when
/// it may not be read (a game, the camera, sharing, "Reduce transparency").
pub(crate) fn look_at(rect: [i32; 4], s: f32) -> Option<f32> {
    let [_, _, w, h] = rect;
    if !tint::lens_sample() || w < 2 || h < 2 || i64::from(w) * i64::from(h) > 4_194_304 {
        return None;
    }
    // It replaces a card that is in this very place: the same picture, the same tone.
    if let Some(t) = held_at(rect) {
        return t.sample.borrow().as_ref().map(|p| p.light);
    }
    let (taken, clean) = read(rect, s, keeps_still(tint::drawing()))?;
    let light = brightness(&taken.shot.cut(rect)?.0);
    SHOT.replace(clean.then(|| Rc::new(taken)));
    Some(light)
}
/// One guarded read of the screen under `rect`; false with it when an older pop-up of ours
/// hides too much of it for a rim.
fn read(plate: [i32; 4], s: f32, big: bool) -> Option<(Taken, bool)> {
    let (rect, step) = room(plate, s, big, HWND::default());
    let [x, y, w, h] = rect;
    let (sw, sh) = ((w / step).max(2), (h / step).max(2));
    demand();
    // Before the reveal; a check that does not arrive in time means live glass only, not a
    // late open.
    GATE.wait_current(Duration::from_millis(40));
    let mut shot = Shot {
        rect,
        step,
        size: [sw, sh],
        pixels: capture(x, y, w, h, sw, sh)?,
    };
    let over = popups_over(rect, HWND::default());
    let clean = over.into_iter().all(|p| shot.patch(p));
    Some((Taken::new(shot), clean))
}
/// One read of the screen and the windows that showed in it.
pub(super) struct Taken {
    shot: Shot,
    behind: Vec<Placed>,
    over: Vec<isize>,
    front: isize,
}
impl Taken {
    fn new(shot: Shot) -> Self {
        let [x, y, w, h] = shot.rect;
        let rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let behind = stacked(rect, None).1;
        let front = front();
        let over = windows_in(rect);
        Self {
            shot,
            behind,
            over,
            front,
        }
    }
}
/// `glass_sys::desktop::stacked_at`; made-up windows while the pixels are.
fn stacked(rect: RECT, own: Option<HWND>) -> (Vec<isize>, Vec<Placed>) {
    #[cfg(test)]
    if FAKE.get() {
        return (Vec::new(), BEHIND.with_borrow(Clone::clone));
    }
    glass_sys::desktop::stacked_at(rect, own)
}
/// Spare room beside a panel, in DIP: its pages are not all one width.
const SPARE: i32 = 64;
/// What to read for a plate, and every how many pixels: for a panel (`big`, or its short side
/// over 96 DIP) the whole height of its screen and a little to each side, so a page change or a
/// longer list is cut from the same read. As much of it as one read may hold (`read_dc`), and
/// only the plate where an older pop-up of ours lies in that room.
fn room(plate: [i32; 4], s: f32, big: bool, own: HWND) -> ([i32; 4], i32) {
    let [x, y, w, h] = plate;
    let fine = reduced(w, h, s).0;
    let alone = (plate, fine);
    let small = !big && (w.min(h) as f32) <= 96. * s;
    let rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let mut screen = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: queries into a local of the right size.
    let known = unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut screen).as_bool()
    };
    if !known {
        return alone;
    }
    let m = screen.rcMonitor;
    let screen = [m.left, m.top, m.right, m.bottom];
    if small {
        let out = widen(plate, screen, (SLIDE * s) as i32, fine);
        return if popups_over(out, own).is_empty() {
            (out, fine)
        } else {
            alone
        };
    }
    let spare = (SPARE as f32 * s) as i32;
    // A pill that grows down into results would not fit a read of every pixel.
    let step = if big && i64::from(w + 2 * spare) * i64::from(m.bottom - m.top) > 1_048_576 {
        fine.max((s.round() as i32).max(2))
    } else {
        fine
    };
    let out = grow(plate, screen, spare, step);
    if popups_over(out, own).is_empty() {
        (out, step)
    } else {
        alone
    }
}
/// The plate with `spare` on both sides and as much of the screen's height `[l, t, r, b]` as one
/// read of every `step`th pixel holds, its corner a whole number of steps from the plate's.
fn grow([x, y, w, h]: [i32; 4], [l, t, r, b]: [i32; 4], spare: i32, step: i32) -> [i32; 4] {
    let down = |room: i32| room.clamp(0, spare) / step * step;
    let (left, right) = (x - down(x - l), x + w + down(r - x - w));
    let most = 1_048_576 / ((right - left) / step).max(1) * step;
    let tall = most.min(b - t).max(h);
    // Around the plate, held on the screen.
    let top = (y - (tall - h) / 2).min(b - tall).max(t).min(y);
    let top = y - (y - top) / step * step;
    let bottom = (top + tall).max(y + h);
    [left, top, right - left, bottom - top]
}
#[test]
fn a_panels_read_holds_the_room_it_can_grow_into() {
    let screen = [0, 0, 2880, 1800];
    // ModePicker at the bottom right: up to the top, down to the bottom, aligned to the step.
    let out = grow([2150, 300, 700, 1476], screen, 128, 2);
    assert_eq!(out, [2022, 0, 858, 1800]);
    // A menu read at every pixel: only as tall as one read holds, around the plate.
    let [x, y, w, h] = grow([1000, 100, 520, 600], screen, 128, 1);
    assert_eq!((x, w), (872, 776));
    assert!(y <= 100 && y + h >= 700 && i64::from(w) * i64::from(h) <= 1_048_576);
}
/// The plate on this thread whose screen picture was cut for `at` and is still true.
fn held_at(at: [i32; 4]) -> Option<Rc<Tune>> {
    let here = |p: &Picture| {
        // (two callers round a DIP differently)
        p.kind == Still::Screen
            && p.at.iter().zip(at).all(|(a, b)| (a - b).abs() <= 2)
            && !outdated(p)
    };
    PLATES.with_borrow(|all| {
        let mut all = all.iter().filter_map(Weak::upgrade);
        all.find(|t| t.sample.borrow().as_ref().is_some_and(here))
    })
}
/// A card opening in place of another (the hovered song card is pinned) takes over its picture:
/// a read now would show the old card. One still on screen while it leaves (a banner) keeps its
/// glass: the new plate gets its own cut of the same read.
fn take_over(
    ui: &Ui,
    t: &Tune,
    at: [i32; 4],
    hwnd: HWND,
    origin: [i32; 2],
    scale: f32,
) -> Result<bool> {
    let Some(old) = held_at(at).filter(|old| old.corner == t.corner) else {
        return Ok(false);
    };
    let staying = (old.sample.borrow().as_ref())
        .filter(|p| on_screen(p.hwnd))
        .and_then(|p| Some((p.kept.clone()?, p.born, p.small, p.behind.clone())));
    if let Some((kept, born, small, behind)) = staying
        && let Some((pixels, size)) = kept.shot.cut(at)
    {
        let step = kept.shot.step;
        let cut = Cut {
            kind: Still::Screen,
            at,
            span: at,
            hwnd,
            origin,
            small,
            behind,
            wall: 0,
            kept: Some(kept),
            seen: Vec::new(),
            fade: None,
            over: false,
            scale,
        };
        // Nothing was read: the privacy check stays due when it was.
        let check = CHECK.get();
        upload(ui, t, pixels, size, scale / step as f32, cut)?;
        CHECK.set(check);
        let mut sample = t.sample.borrow_mut();
        let Some(p) = sample.as_mut() else {
            return Ok(false);
        };
        // Its life counts from the read, not from this cut.
        p.born = born;
        p._attached = attached(hwnd);
        return Ok(true);
    }
    let Some(mut p) = old.release() else {
        return Ok(false);
    };
    old.expose();
    (p.at, p.hwnd, p.origin) = (at, hwnd, origin);
    p._attached = attached(hwnd);
    t.bind(&p.sprite)?;
    t.put(&p.sprite)?;
    if p.pinned {
        t.pin(&mut p)?;
    }
    t.sample.replace(Some(p));
    t.judge(false);
    old.judge(true);
    t.apply(t.t.get())?;
    Ok(true)
}
fn attached(hwnd: HWND) -> Option<Attached> {
    let yes = windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut());
    // SAFETY: our panel owns hwnd. The sentinel is never dereferenced.
    let set = unsafe { SetPropW(hwnd, ATTACHED, Some(yes)) };
    set.is_ok().then_some(Attached(hwnd))
}
/// `prepare` for a hidden proof host. The picture is cut from `wall` (packed BGRA of
/// `ww` x `wh` pixels lying under the host's content), never from the screen.
pub(crate) fn proof_lens(
    ui: &Ui,
    hwnd: HWND,
    tree: &Node,
    lights: &HashMap<usize, Lighting>,
    s: f32,
    margin: i32,
    (wall, [ww, wh]): (&[u8], [u32; 2]),
) -> Result<()> {
    let plates = plates(tree, lights);
    if plates.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let mut r = RECT::default();
    // SAFETY: only the owning host's HWND.
    unsafe { GetWindowRect(hwnd, &mut r)? };
    for (node, t, at) in plates {
        t.clear_sample();
        if still(t.surface, tint::liquid(), false) == Still::None {
            continue;
        }
        let size = t.root.as_ref().ok_or(E_FAIL)?.Size()?;
        let [x, y, w, h] = bounds(node, at, s);
        let (x, y) = (x + margin, y + margin);
        if wall.len() as u64 != u64::from(ww) * u64::from(wh) * 4
            || x < 0
            || y < 0
            || w < 2
            || h < 2
            || i64::from(x) + i64::from(w) > i64::from(ww)
            || i64::from(y) + i64::from(h) > i64::from(wh)
            || t.body.is_none()
            || !plate_fits(size, s)
        {
            return Err(E_INVALIDARG.into());
        }
        let (step, sw, sh) = reduced(w, h, s);
        // Box average, as GDI's HALFTONE stretch does for the live read.
        let mut pixels = Vec::with_capacity((sw * sh * 4) as usize);
        for j in 0..sh {
            let rows = y + j * h / sh..y + (j + 1) * h / sh;
            for i in 0..sw {
                let columns = x + i * w / sw..x + (i + 1) * w / sw;
                let mut sum = [0u32; 4];
                for row in rows.clone() {
                    for column in columns.clone() {
                        let at = (row as usize * ww as usize + column as usize) * 4;
                        for (c, v) in sum.iter_mut().zip(&wall[at..at + 4]) {
                            *c += u32::from(*v);
                        }
                    }
                }
                let n = (rows.len() * columns.len()).max(1) as u32;
                pixels.extend(sum.map(|v| (v / n) as u8));
            }
        }
        upload(
            ui,
            t,
            pixels,
            [sw, sh],
            s / step as f32,
            Cut::proof([r.left + x, r.top + y, w, h]),
        )?;
        if t.sample.borrow().is_none() {
            return Err(E_FAIL.into());
        }
    }
    Ok(())
}
/// Visible and not cloaked (a kept panel is parked cloaked). Unknown counts as on screen.
pub(crate) fn on_screen(hwnd: HWND) -> bool {
    #[cfg(test)]
    if SHOWN.get() {
        return true;
    }
    let mut cloaked = 0u32;
    // SAFETY: read-only state of the owning host's HWND, into a local.
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && !(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                && cloaked != 0)
    }
}
/// Marks a host that comes and goes over others (a menu, a card), so another one never bakes
/// it into its own rim.
const POPUP: windows::core::PCWSTR = windows::core::w!("GlassV2.Popup");
pub(crate) fn mark_popup(hwnd: HWND, on: bool) {
    // SAFETY: a boolean property on our own window, never dereferenced.
    unsafe {
        if on {
            let yes = windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut());
            let _ = SetPropW(hwnd, POPUP, Some(yes));
        } else {
            let _ = RemovePropW(hwnd, POPUP);
        }
    }
}
/// Where our own pop-ups other than `own` are on screen over `rect`: [left, top, right, bottom].
fn popups_over(rect: [i32; 4], own: HWND) -> Vec<[i32; 4]> {
    #[cfg(test)]
    if FAKE.get() {
        return OVER.with_borrow(Clone::clone);
    }
    struct Find([i32; 4], Vec<[i32; 4]>, HWND);
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: `Find` outlives the synchronous enumeration; the rest are queries.
        unsafe {
            let f = &mut *(data.0 as *mut Find);
            let (mut r, [x, y, w, h]) = (RECT::default(), f.0);
            if hwnd != f.2
                && !GetPropW(hwnd, POPUP).is_invalid()
                && on_screen(hwnd)
                && GetWindowRect(hwnd, &mut r).is_ok()
                && r.left < x + w
                && x < r.right
                && r.top < y + h
                && y < r.bottom
            {
                f.1.push([r.left, r.top, r.right, r.bottom]);
            }
            true.into()
        }
    }
    let mut find = Find(rect, Vec::new(), own);
    // SAFETY: a plain callback on a local value that outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM((&raw mut find) as isize)) };
    find.1
}
pub(crate) fn prepare(
    ui: &Ui,
    hwnd: HWND,
    tree: &Node,
    lights: &HashMap<usize, Lighting>,
    s: f32,
    margin: i32,
) -> Result<()> {
    // Never sample a visible copy of itself.
    if on_screen(hwnd) {
        return Ok(());
    }
    for (_, t, _) in plates(tree, lights) {
        t.clear_sample();
    }
    if !tint::lens_sample() {
        return Ok(());
    }
    let (g, game) = (tint::liquid(), game_active());
    let mut plates = placed(hwnd, tree, lights, s, margin);
    plates.retain(|(t, _)| !t.covered.get() && still(t.surface, g, game) == Still::Screen);
    let mut origin = RECT::default();
    // SAFETY: only the owning host's HWND.
    unsafe { GetWindowRect(hwnd, &mut origin)? };
    let origin = [origin.left, origin.top];
    plates.retain(|(t, at)| !take_over(ui, t, *at, hwnd, origin, s).unwrap_or(false));
    let Some([x, y, w, h]) = union(plates.iter().map(|p| p.1)) else {
        return Ok(());
    };
    // A window still flying would stay in it. A big panel then goes without; a pop-up's read
    // gives its brightness only, and it reads again once all rests.
    let flying = glass_sys::desktop::shuffled_within(300);
    if i64::from(w) * i64::from(h) > 4_194_304 {
        return Ok(());
    }
    let owe = |plates: &[(&Rc<Tune>, [i32; 4])]| -> Result<()> {
        if !game {
            for (t, at) in plates {
                t.owe(ui, *at, hwnd, origin, s)?;
            }
        }
        Ok(())
    };
    if flying && plates.iter().any(|(t, _)| keeps_still(t.surface)) {
        return owe(&plates);
    }
    let holds = |taken: &Rc<Taken>| {
        let [a, b, c, d] = taken.shot.rect;
        a <= x && b <= y && a + c >= x + w && b + d >= y + h
    };
    let taken = match SHOT.take().filter(holds) {
        Some(taken) => taken,
        None => {
            let big = plates.iter().any(|(t, _)| keeps_still(t.surface));
            let Some((taken, true)) = read([x, y, w, h], s, big) else {
                return owe(&plates);
            };
            Rc::new(taken)
        }
    };
    for (t, at) in plates {
        let span = (taken.shot).around(at, (SLIDE * s) as i32);
        let Some((pixels, size)) = taken.shot.cut(span) else {
            continue;
        };
        let [x, y, w, h] = at;
        let rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let cut = Cut {
            kind: Still::Screen,
            at,
            span,
            hwnd,
            origin,
            small: !keeps_still(t.surface),
            behind: glass_sys::desktop::stacked_at(rect, None).1,
            wall: 0,
            // A window still flying is in it: read again, never cut again.
            kept: (!flying).then(|| taken.clone()),
            seen: taken.over.clone(),
            fade: None,
            over: false,
            scale: s,
        };
        upload(ui, t, pixels, size, s / taken.shot.step as f32, cut)?;
        if let Some(p) = t.sample.borrow_mut().as_mut() {
            p._attached = attached(hwnd);
        }
        // Refused at the last moment: owed, or the plate would stay without one until closed.
        if t.sample.borrow().is_none() {
            owe(&[(t, at)])?;
            continue;
        }
        if flying {
            let now = crate::Motion {
                instant: true,
                ..crate::input::feel()
            };
            t.outdate(at, Instant::now(), now, false);
        }
    }
    if !ui.proof_materials() {
        watch();
    }
    Ok(())
}
/// What a picture was cut from, and how it goes in.
pub(super) struct Cut {
    kind: Still,
    at: [i32; 4],
    /// What the pixels cover; more than `at` on a resize.
    span: [i32; 4],
    hwnd: HWND,
    origin: [i32; 2],
    small: bool,
    behind: Vec<Placed>,
    wall: u64,
    kept: Option<Rc<Taken>>,
    /// The Glass windows in a read that is not kept (a window was still flying).
    seen: Vec<isize>,
    /// The plate is on screen: it fades in with this motion.
    fade: Option<crate::Motion>,
    /// It is the same read cut again: the one before stays under it until it is in.
    over: bool,
    /// The host's device pixels per DIP (a screen picture's retake needs it).
    scale: f32,
}
impl Cut {
    pub(super) fn wall(at: [i32; 4], hwnd: HWND, wall: u64, fade: Option<crate::Motion>) -> Self {
        Self {
            kind: Still::Wall,
            hwnd,
            wall,
            fade,
            ..Self::proof(at)
        }
    }
    pub(super) fn proof(at: [i32; 4]) -> Self {
        Self {
            kind: Still::Screen,
            at,
            span: at,
            hwnd: HWND::default(),
            origin: [0; 2],
            small: false,
            behind: Vec::new(),
            wall: 0,
            kept: None,
            seen: Vec::new(),
            fade: None,
            over: false,
            scale: 1.,
        }
    }
}
impl Tune {
    /// A picture's sprite, not mounted yet: blurred and washed as a whole, cut to the outline.
    fn sprite(
        &self,
        ui: &Ui,
        source: &CompositionSurfaceBrush,
    ) -> Result<(SpriteVisual, CompositionPropertySet)> {
        let (group, mask) = (
            self.group.as_ref().ok_or(E_FAIL)?,
            self.mask.as_ref().ok_or(E_FAIL)?,
        );
        // (Always with a wash input: a plate mounted again may gain or lose its colour.)
        let brush = ui.materials().backdrop(&ui.c, &source.cast()?, 0, 1)?;
        let look = brush.cast::<CompositionEffectBrush>()?.Properties()?;
        let sprite = layer(&ui.c, group, &brush, Some(mask), 1.)?;
        group.Children()?.Remove(&sprite)?;
        self.bind(&sprite)?;
        if let Some(factory) = ui.materials().filters.borrow().get(&(0, true)) {
            self.maker
                .replace(Some((ui.graphics.clone(), factory.clone())));
        }
        Ok((sprite, look))
    }
    /// The corner and the plate's colour are this mount's.
    fn bind(&self, sprite: &SpriteVisual) -> Result<()> {
        let brush = sprite.Brush()?.cast::<CompositionMaskBrush>()?;
        brush.SetMask(self.mask.as_ref().ok_or(E_FAIL)?)?;
        let drawn = brush.Source()?.cast::<CompositionEffectBrush>()?;
        match &self.wash {
            Some((wash, _)) => drawn.SetSourceParameter(h!("Tint"), wash),
            None => {
                let none = sprite.Compositor()?;
                let none = none.CreateColorBrushWithColor(crate::native::rgba(0))?;
                drawn.SetSourceParameter(h!("Tint"), &none)
            }
        }
    }
}
impl Tune {
    /// No picture could be read before the reveal (the privacy check had not answered, an older
    /// pop-up lay over too much, a window was still flying): the plate would stay solid until
    /// closed, so one is owed, read once what is behind rests (`look`, with its own guards).
    fn owe(&self, ui: &Ui, at: [i32; 4], hwnd: HWND, origin: [i32; 2], scale: f32) -> Result<()> {
        if self.group.is_none() || self.mask.is_none() {
            return Ok(());
        }
        let blank = Node::leaf(
            2,
            2,
            Paint::Image {
                width: 2,
                height: 2,
                bgra: vec![0; 16].into(),
            },
        )?;
        let surface = ui.raster(&blank, 1.)?;
        let source = ui.c.CreateSurfaceBrushWithSurface(&surface)?;
        source.SetStretch(CompositionStretch::Fill)?;
        let (sprite, look) = self.sprite(ui, &source)?;
        let plate = [at[0] - origin[0], at[1] - origin[1], at[2], at[3]];
        let Some(seen) = behind(hwnd, plate) else {
            return Ok(());
        };
        demand();
        let now = Instant::now();
        self.want.replace(Some(Want {
            sprite,
            look,
            surface,
            source,
            small: !keeps_still(self.surface),
            hwnd,
            scale,
            plate,
            light: None,
            since: now,
            next: now + LOOK,
            seen,
            again: false,
            stale: false,
            tries: 0,
            watched: !ui.proof_materials(),
        }));
        Ok(())
    }
}
/// Bend the rim of the plate's part of `pixels` (which cover `span`, the plate `at` or more,
/// on the screen), and give that part's mean brightness and its `spread`.
fn bend_plate(
    pixels: &mut [u8],
    [sw, sh]: [i32; 2],
    at: [i32; 4],
    span: [i32; 4],
    root: f32,
    radius: u32,
    dip: f32,
) -> (f32, [f32; 2]) {
    let [px, py, pw, ph] = if span == at {
        [0, 0, sw, sh]
    } else {
        let [x, y, w, h] = at;
        let [a, b, c, _] = span;
        let per = (c / sw).max(1);
        let (px, py) = (((x - a) / per).min(sw - 2), ((y - b) / per).min(sh - 2));
        [
            px,
            py,
            (w / per).clamp(2, sw - px),
            (h / per).clamp(2, sh - py),
        ]
    };
    let row = |j: i32| {
        let from = ((py + j) * sw + px) as usize * 4;
        from..from + pw as usize * 4
    };
    let mut plate: Vec<u8> = (0..ph).flat_map(|j| &pixels[row(j)]).copied().collect();
    let light = brightness(&plate);
    let range = spread(&plate, pw as usize, ph as usize);
    // (The corner is in device pixels, `root` of them across the plate.)
    bend::bend(
        &mut plate,
        pw as usize,
        ph as usize,
        radius as f32 / (root / pw as f32),
        dip,
    );
    for (j, line) in (0..ph).zip(plate.chunks_exact(pw as usize * 4)) {
        pixels[row(j)].copy_from_slice(line);
    }
    // (The read's fourth byte is not an alpha: what lies round the plate is opaque too.)
    pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    (light, range)
}
/// Bend the rim of `pixels` (`dip` samples per DIP) and mount them. The glass value only
/// sets the sprite's blur, so nothing is baked again when it moves.
pub(super) fn upload(
    ui: &Ui,
    t: &Tune,
    mut pixels: Vec<u8>,
    [sw, sh]: [i32; 2],
    dip: f32,
    cut: Cut,
) -> Result<()> {
    let (Some(root), Some(group), Some(_)) = (&t.root, &t.group, &t.mask) else {
        return Ok(());
    };
    let (light, range) = bend_plate(
        &mut pixels,
        [sw, sh],
        cut.at,
        cut.span,
        root.Size()?.X,
        t.corner.0,
        dip,
    );
    // A list that changes with every letter is cut again while its last cut still fades in:
    // drawn over in place, or the rim would thin with each one.
    let crossing = (t.sample.borrow().as_ref()).is_some_and(|p| t.crossing(p));
    if cut.over && crossing {
        if let Some(p) = t.sample.borrow_mut().as_mut() {
            redraw(&p.surface, &pixels, [sw, sh])?;
            (p.at, p.span) = (cut.at, cut.span);
            (p.origin, p.light, p.behind) = (cut.origin, light, cut.behind);
            p.range = range;
            if p.pinned {
                t.pin(p)?;
            }
        }
        t.judge(true);
        return t.apply(t.t.get());
    }
    let image = Node::leaf(
        sw as u32,
        sh as u32,
        Paint::Image {
            width: sw as u32,
            height: sh as u32,
            bgra: pixels.into(),
        },
    )?;
    let surface = ui.raster(&image, 1.)?;
    let source = ui.c.CreateSurfaceBrushWithSurface(&surface)?;
    source.SetStretch(CompositionStretch::Fill)?;
    if !tint::lens_sample() {
        return Ok(());
    }
    let guarded = cut.kind == Still::Screen;
    if guarded && !ui.proof_materials() && !allowed() {
        return Ok(());
    }
    let (sprite, look) = t.sprite(ui, &source)?;
    // A new cut of the same read is whole at once; the one up stays on top and leaves.
    let mut before_it = None;
    if cut.over {
        before_it = t.sample.take().map(|p| p.sprite);
        if let Some((before, _)) = t.fading.take() {
            group.Children()?.Remove(&before)?;
        }
    } else if let Some(motion) = cut.fade {
        t.fade_sample(motion);
    } else {
        t.clear_sample();
    }
    t.put(&sprite)?;
    let blend = cut.fade.is_some();
    let arriving = match cut.fade.filter(|m| !m.instant && !cut.over) {
        Some(motion) => {
            sprite.SetOpacity(0.)?;
            Some(fade(&sprite, 1., motion)?)
        }
        None => None,
    };
    if let Some(old) = before_it {
        let layers = group.Children()?;
        layers.Remove(&old)?;
        // Removed once it is gone (`land`).
        if let Some(motion) = cut.fade.filter(|m| !m.instant) {
            layers.InsertAbove(&old, &sprite)?;
            let done = fade_out(&old, motion, RESIZE_MS)?;
            t.fading.replace(Some((old, done)));
        }
    }
    if guarded && !ui.proof_materials() {
        CHECK.set(Some(Instant::now() + INTERVAL));
    }
    let read_front = cut.kept.as_ref().map_or_else(front, |k| k.front);
    let own = cut.hwnd.0 as isize;
    let seen_in = (cut.kept.as_ref().map_or(&cut.seen, |k| &k.over).iter())
        .copied()
        .filter(|h| *h != own)
        .collect();
    t.sample.replace(Some(Picture {
        range,
        front: read_front,
        turned: None,
        sprite,
        look,
        kind: cut.kind,
        at: cut.at,
        source,
        span: cut.span,
        pinned: false,
        hwnd: cut.hwnd,
        origin: cut.origin,
        small: cut.small,
        born: Instant::now(),
        behind: cut.behind,
        over: seen_in,
        wall: cut.wall,
        kept: cut.kept,
        light,
        arriving,
        surface,
        scale: cut.scale,
        tries: 0,
        _held: guarded.then(|| GATE.hold()),
        _attached: None,
    }));
    // Held to the screen from its first frame: a plate that slides in is a window onto it.
    if let Some(p) = t.sample.borrow_mut().as_mut()
        && !p.hwnd.is_invalid()
    {
        let _ = t.pin(p);
    }
    t.judge(blend);
    t.apply(t.t.get())
}

#[test]
fn bend_gdi_crop_and_cleanup() -> Result<()> {
    // SAFETY: The source is an offscreen GDI bitmap we own. No desktop pixels are read.
    unsafe {
        let dc = CreateCompatibleDC(None);
        assert!(!dc.is_invalid());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 720,
                biHeight: -1420,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let old = SelectObject(dc, bmp.into());
        assert!(!old.is_invalid());
        assert!(PatBlt(dc, 0, 0, 720, 1420, BLACKNESS).as_bool());
        assert!(PatBlt(dc, 40, 0, 16, 1420, WHITENESS).as_bool());
        let mut times = Vec::new();
        for _ in 0..24 {
            let start = std::time::Instant::now();
            let mut pixels = read_dc(dc, [8, 0, 704, 1420], [176, 355]).ok_or(E_FAIL)?;
            assert_eq!(pixels[(8 * 4)..(8 * 4 + 3)], [255; 3]);
            bend::bend(&mut pixels, 176, 355, 17.5, 0.5);
            times.push(start.elapsed().as_micros());
        }
        SelectObject(dc, old);
        assert!(DeleteObject(bmp.into()).as_bool());
        assert!(DeleteDC(dc).as_bool());
        times.sort_unstable();
        eprintln!(
            "GDI owned crop + bend median_us={} p95_us={}",
            times[12], times[22]
        );
    }
    Ok(())
}

#[test]
#[ignore = "read-only real guard timing, no screen reads or setting changes"]
fn lens_guard_latency() {
    assert!(!glass_sys::desktop::game_holds_screen());
    tint::load();
    assert!(tint::lens_sample());
    demand();
    // Allow time for the first asynchronous camera status. A denial still blocks. Never
    // enable local sampling on the owner's behalf just to obtain a timing.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) && !allowed() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut times = Vec::new();
    let mut permitted = 0;
    for _ in 0..20 {
        let start = Instant::now();
        permitted += usize::from(allowed());
        times.push(start.elapsed().as_micros());
    }
    eprintln!(
        "ready={} power={} overlay={} sharing={}",
        GATE.lock().is_some_and(|v| fresh(v.checked)),
        on_mains(),
        glass_sys::desktop::capture_overlay(),
        glass_sys::notifications::sharing()
    );
    times.sort_unstable();
    eprintln!(
        "guard eligible={permitted} median_us={} p95_us={}",
        times[10], times[18]
    );
}

#[test]
#[ignore = "GLASS_LIVE_LENS=1, explicit local sampling consent and the real 200% desktop, no pixel output"]
fn live_lens_attachment() -> Result<()> {
    use crate::Kind;
    assert!(!glass_sys::desktop::game_holds_screen());
    tint::load();
    assert!(tint::lens_sample());

    let ui = Ui::new()?;
    assert_eq!(glass_sys::preview::display().percent, 200);
    let start = Instant::now();
    while !allowed() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(allowed(), "sampling unavailable");
    for (surface, w, h, x, y) in [
        (tint::Surface::PANEL, 360, 752, 2100, 100),
        (tint::Surface::Apps, 680, 472, 760, 1000),
    ] {
        tint::draw_as(Some(surface));
        let node = Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: 0x40172648,
                radius: 28.,
                border: None,
            },
        )?
        .keyed(2)
        .material(Style {
            squircle: true,
            ..Default::default()
        });
        let mut host = ui.host(Kind::Bar, &node, 200, true)?;
        host.place([x, y], 28., 0)?;
        assert!(!host.visible());
        let adapter = host.adapter()?;
        let bytes = || -> Result<u64> {
            let (a, b) = glass_sys::gpu_bytes(&adapter)?;
            Ok(a + b)
        };
        let active = || {
            PLATES.with_borrow(|v| {
                v.iter()
                    .filter_map(Weak::upgrade)
                    .any(|t| t.sample.borrow().is_some())
            })
        };
        let before = bytes()?;
        let started = Instant::now();
        host.prepare_lens();
        let elapsed = started.elapsed();
        assert!(active(), "no lens attached");
        std::thread::sleep(Duration::from_millis(60));
        eprintln!(
            "live lens {w}x{h} prepare_us={} gpu_delta={} B",
            elapsed.as_micros(),
            bytes()?.saturating_sub(before)
        );
        let hwnd = host.hwnd();
        // SAFETY: read only the property of this test's own window.
        let attached = || unsafe { !GetPropW(hwnd, ATTACHED).is_invalid() };
        assert!(attached());
        // New HWNDs receive an initial power report on the first message pump.
        crate::Input::pump(&mut [])?;
        host.sync_dpi()?;
        assert!(
            attached() && active(),
            "lost lens after initial power snapshot"
        );
        host.clear_lens();
        assert!(!active() && !attached());
    }
    Ok(())
}

/// A hidden proof plate on this thread's surface. The host is never shown.
#[cfg(test)]
fn plate_host<'a>(ui: &'a Ui, surface: Option<tint::Surface>) -> Result<crate::Host<'a>> {
    tint::draw_as(surface);
    let node = Node::leaf(
        336,
        204,
        Paint::Rect {
            argb: 0x40172648,
            radius: 28.,
            border: None,
        },
    )?
    .keyed(2)
    .material(Style {
        squircle: true,
        ..Default::default()
    });
    ui.host(crate::Kind::Bar, &node, 200, false)
}
#[cfg(test)]
fn newest() -> Rc<Tune> {
    PLATES
        .with_borrow(|p| p.iter().rev().find_map(Weak::upgrade))
        .expect("a named plate")
}
#[cfg(test)]
fn sampled() -> bool {
    PLATES.with_borrow(|p| {
        p.iter()
            .filter_map(Weak::upgrade)
            .any(|t| t.sample.borrow().is_some())
    })
}
/// Synthetic grey pixels through the real upload.
#[cfg(test)]
fn attach(ui: &Ui, t: &Tune) -> Result<()> {
    let pixels = vec![128; 168 * 102 * 4];
    upload(ui, t, pixels, [168, 102], 0.5, Cut::proof([0; 4]))
}

#[test]
fn a_wait_without_a_host_drops_a_denied_sample() -> Result<()> {
    let ui = Ui::new_proof()?;
    let _host = plate_host(&ui, Some(tint::Surface::PANEL))?;
    tint::force_lens(Some((75, true)));
    attach(&ui, &newest())?;
    assert!(sampled());
    // The switch going off is the one denial a test can make without the mic or camera.
    tint::force_lens(Some((75, false)));
    CHECK.set(Some(Instant::now()));
    crate::Input::wait_events(None, &[], Duration::ZERO)?;
    assert!(!sampled());
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}

#[test]
fn apply_keeps_an_apps_sample() -> Result<()> {
    let ui = Ui::new_proof()?;
    let _host = plate_host(&ui, Some(tint::Surface::Apps))?;
    let t = newest();
    tint::force_lens(Some((75, true)));
    attach(&ui, &t)?;
    // Unplugging does not take a big panel's picture away.
    SUPPLY.set(Some((Instant::now(), false)));
    t.apply(0.)?;
    assert!(sampled(), "a retune keeps the rim");
    tint::force_lens(Some((75, false)));
    t.apply(0.)?;
    assert!(!sampled());
    SUPPLY.set(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
#[test]
fn prepare_attaches_from_fake_pixels() -> Result<()> {
    use tint::Surface::*;
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    // Big panels at every value and pop-ups above 0 read the screen once; the menu bar and
    // the Dock never do (theirs is the wallpaper).
    for (surface, frost, mains, wanted) in [
        (Some(Apps), 0, true, true),
        (Some(Games), 0, true, true),
        (Some(Apps), 100, true, true),
        (Some(Apps), 0, false, true),
        (Some(Menus), 0, true, true),
        (Some(Menus), 60, false, true),
        (Some(Menus), 100, true, false),
        (Some(Dock), 0, true, false),
        (Some(Bar), 0, true, false),
        (None, 0, true, false),
    ] {
        tint::force_liquid(Some(100 - frost));
        tint::force_lens(None);
        let host = plate_host(&ui, surface)?;
        tint::force_lens(Some((75, true)));
        SUPPLY.set(Some((Instant::now(), mains)));
        GRABS.set(0);
        host.sample_now()?;
        let got = sampled();
        assert_eq!(got, wanted, "{surface:?} frost {frost} mains {mains}");
        assert_eq!(
            GRABS.get() > 0,
            wanted,
            "{surface:?} frost {frost} mains {mains}"
        );
        host.clear_lens();
        tint::force_liquid(None);
    }
    SUPPLY.set(None);
    FAKE.set(false);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A picture holds a window of ours that has since closed: read again at once, once.
#[test]
fn a_window_that_left_the_read_is_read_away() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    UNDER.set(vec![77]);
    let host = plate_host(&ui, Some(tint::Surface::Menus))?;
    host.sample_now()?;
    let t = newest();
    GRABS.set(0);
    t.reread_left(Instant::now());
    assert_eq!(GRABS.get(), 0, "it is still there");
    UNDER.take();
    GONE.set(vec![77]);
    t.reread_left(Instant::now());
    assert_eq!(GRABS.get(), 1, "read at once");
    assert!(t.pictured() && t.fading.borrow().is_some(), "crossed over");
    t.reread_left(Instant::now());
    assert_eq!(GRABS.get(), 1);
    GONE.take();
    FAKE.set(false);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// Clicking the icon whose tip is up, and pinning the hovered song card.
#[test]
fn a_card_over_an_older_pop_up_still_gets_its_picture() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let first = plate_host(&ui, Some(tint::Surface::Menus))?;
    let mut r = RECT::default();
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowRect(first.hwnd(), &mut r)? };
    OVER.set(vec![[r.left, r.top, r.left + 200, r.top + 60]]);
    first.sample_now()?;
    let old = newest();
    assert!(old.pictured(), "a small tip over it");
    // The next one lies exactly over the first, which hides everything there.
    OVER.set(vec![[r.left, r.top, r.right, r.bottom]]);
    let second = plate_host(&ui, Some(tint::Surface::Menus))?;
    GRABS.set(0);
    second.sample_now()?;
    assert!(newest().pictured() && old.sample.borrow().is_none());
    assert_eq!(GRABS.get(), 0, "handed over, nothing read");
    // Nothing to hand over and all of it hidden: live glass only.
    second.clear_lens();
    second.sample_now()?;
    assert!(!sampled() && GRABS.get() == 1);
    OVER.take();
    FAKE.set(false);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
#[test]
fn a_card_that_leaves_keeps_its_glass_beside_the_new_one() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let first = plate_host(&ui, Some(tint::Surface::Menus))?;
    first.sample_now()?;
    let old = newest();
    let (at, hwnd) = {
        let sample = old.sample.borrow();
        let p = sample.as_ref().expect("picture");
        (p.at, p.hwnd)
    };
    let second = plate_host(&ui, Some(tint::Surface::Menus))?;
    let new = newest();
    // The first banner is still on screen while the next one opens.
    SHOWN.set(true);
    assert!(take_over(&ui, &new, at, second.hwnd(), [at[0], at[1]], 1.)?);
    SHOWN.set(false);
    assert!(new.pictured(), "the new card has its picture");
    assert!(old.pictured(), "the leaving one keeps its own");
    assert_eq!(old.sample.borrow().as_ref().map(|p| p.hwnd), Some(hwnd));
    FAKE.set(false);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
#[test]
fn proof_lens_refuses_a_real_host() -> Result<()> {
    // Two pixels per DIP under a 336 x 204 plate.
    let wall = vec![128; 672 * 408 * 4];
    // One Ui per thread.
    for wanted in [false, true] {
        let wall = wall.clone();
        std::thread::spawn(move || -> Result<()> {
            let ui = if wanted { Ui::new_proof()? } else { Ui::new()? };
            GRABS.set(0);
            let host = plate_host(&ui, Some(tint::Surface::Games))?;
            tint::force_lens(Some((75, true)));
            assert_eq!(host.proof_lens(&wall, [672, 408]).is_ok(), wanted);
            assert_eq!(sampled(), wanted);
            // The production reveal path: a hidden or proof host never reads.
            host.prepare_lens();
            host.clear_lens();
            assert_eq!(GRABS.get(), 0);
            Ok(())
        })
        .join()
        .expect("proof_lens thread")?;
    }
    Ok(())
}
#[cfg(test)]
fn calm() -> crate::Motion {
    crate::Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    }
}
/// An event fades the picture over live glass, never cuts it; one that landed is released;
/// with animations off it goes at once.
#[test]
fn a_picture_fades_and_the_live_rim_takes_over() -> Result<()> {
    let ui = Ui::new_proof()?;
    let host = plate_host(&ui, Some(tint::Surface::PANEL))?;
    tint::force_lens(Some((75, true)));
    let t = newest();
    let stack = t
        .stack
        .clone()
        .expect("live bands under a big panel's picture");
    let layers = |t: &Tune| {
        t.group
            .as_ref()
            .and_then(|g| g.Children().ok()?.Count().ok())
    };
    let bare = layers(&t);
    assert!(stack.IsVisible()?, "no picture yet: the rim is live");
    attach(&ui, &t)?;
    assert!(
        t.pictured() && !stack.IsVisible()?,
        "nothing drawn under it"
    );
    t.fade_sample(calm());
    assert!(
        !t.pictured() && stack.IsVisible()?,
        "the live rim is back at once"
    );
    assert_eq!(
        layers(&t),
        bare.map(|n| n + 1),
        "the picture is still on its way out"
    );
    let start = Instant::now();
    while t.fading.borrow().is_some() {
        assert!(start.elapsed() < Duration::from_secs(3), "never released");
        crate::Input::pump(&mut [])?;
        crate::Input::wait(&host, Duration::from_millis(20))?;
    }
    assert_eq!(layers(&t), bare);
    attach(&ui, &t)?;
    let off = crate::Motion {
        instant: true,
        ..calm()
    };
    t.fade_sample(off);
    assert!(t.fading.borrow().is_none() && layers(&t) == bare);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A plate that mounts again at the same size (the charger, the theme) keeps its picture; one
/// that changed size lets it fade.
#[test]
fn a_remounted_plate_keeps_its_picture() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut host = plate_host(&ui, Some(tint::Surface::PANEL))?;
    tint::force_lens(Some((75, true)));
    let wall = vec![128; 672 * 408 * 4];
    host.proof_lens(&wall, [672, 408])?;
    let before = newest();
    host.remount_plates()?;
    let t = newest();
    assert!(!Rc::ptr_eq(&before, &t), "mounted again");
    assert!(t.pictured() && before.sample.borrow().is_none());
    host.set_tree(host.tree.clone())?;
    assert!(t.pictured(), "nothing moved");
    host.place([40, 60], 28., 0)?;
    assert!(!newest().pictured(), "it was cut for another place");
    host.proof_lens(&wall, [672, 408])?;
    let mut wider = host.tree.clone();
    wider.width += 20;
    host.set_tree(wider)?;
    assert!(!newest().pictured(), "a picture is never stretched");
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// What is behind a pop-up changes: its picture goes, the plate stays clear, and one new read
/// is asked for as soon as it rests. No read while a guard holds. The clock is made up.
#[test]
fn the_bend_comes_back_once_the_background_rests() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let host = plate_host(&ui, Some(tint::Surface::Menus))?;
    let t = newest();
    let mut r = RECT::default();
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowRect(host.hwnd(), &mut r)? };
    let at = [r.left, r.top, 672, 408];
    let open = || -> Result<()> {
        let cut = Cut {
            hwnd: host.hwnd(),
            origin: [r.left, r.top],
            small: true,
            scale: 2.,
            ..Cut::proof(at)
        };
        upload(&ui, &t, vec![128; 672 * 408 * 4], [672, 408], 2., cut)
    };
    let solid = Some(readable(0x172648, None));
    let ms = Duration::from_millis;
    let yes = |_: HWND| true;
    let go = || Some(true);

    open()?;
    let clear = t.filled.get();
    assert!(sampled() && clear != solid);
    let t0 = Instant::now();
    GRABS.set(0);
    t.outdate(at, t0, calm(), false);
    assert!(!sampled(), "the old picture leaves");
    assert_eq!(t.filled.get(), clear, "and the plate does not turn solid");
    assert_eq!(t.look(t0 + ms(30), yes, go), Some(ms(30)), "too soon");
    assert_eq!((GRABS.get(), sampled()), (0, false));
    assert_eq!(t.look(t0 + LOOK, yes, go), None);
    assert_eq!((GRABS.get(), sampled()), (1, true), "read after {LOOK:?}");
    assert!(LOOK <= ms(150));
    let mut affinity = 1;
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowDisplayAffinity(host.hwnd(), &mut affinity)? };
    assert_eq!(affinity, 0, "captured again by others");

    // A drag: nothing is read while the list keeps changing, and the plate turns solid.
    // (Between two waits `guard_wait` drops the read; so does this test.)
    SHOT.take();
    GRABS.set(0);
    t.outdate(at, t0, calm(), false);
    for i in 1..10 {
        BEHIND.set(vec![(1, [i, 0, 9, 9])]);
        assert!(t.look(t0 + LOOK * i as u32, yes, go).is_some());
    }
    assert_eq!((GRABS.get(), t.filled.get()), (0, solid));
    assert_eq!(t.look(t0 + LOOK * 10, yes, go), None, "it rests");
    assert_eq!(GRABS.get(), 1);

    // The guards: camera, capture and sharing are `allowed`; then a game; then the switch.
    for guard in ["camera or capture", "game", "switch", "hidden", "dark"] {
        open()?;
        GRABS.set(0);
        t.outdate(at, t0, calm(), false);
        GAME_CHECK.set(Some((Instant::now() + ms(60_000), guard == "game")));
        tint::force_lens(Some((75, guard != "switch")));
        DARK.set(guard == "dark");
        let shown = |_: HWND| guard != "hidden";
        let allowed = || Some(guard != "camera or capture");
        assert_eq!(t.look(t0 + LOOK, shown, allowed), None, "{guard}");
        assert_eq!((GRABS.get(), sampled()), (0, false), "{guard}");
        assert!(t.want.borrow().is_none(), "{guard}: nothing is kept");
        DARK.set(false);
        GAME_CHECK.set(Some((Instant::now() + ms(60_000), false)));
        tint::force_lens(Some((75, true)));
        assert_eq!(t.look(t0 + LOOK * 2, yes, go), None, "{guard}: no retry");
        assert_eq!(GRABS.get(), 0);
    }
    // A privacy refusal or a hidden surface takes the debt with the picture.
    open()?;
    t.outdate(at, t0, calm(), false);
    t.clear_sample();
    assert!(t.want.borrow().is_none() && t.filled.get() == solid);
    // Past its life (a video behind it): one new read, or an open pop-up stayed solid.
    open()?;
    SHOT.take();
    GRABS.set(0);
    t.outdate(at, t0 + LIFE * 2, calm(), false);
    assert_eq!(t.look(t0 + LIFE * 2 + LOOK, yes, go), None);
    assert_eq!((GRABS.get(), sampled()), (1, true));

    // Something behind that never stops: the reads thin out instead of running in a loop.
    open()?;
    GRABS.set(0);
    let mut now = Instant::now();
    let end = now + ms(60_000);
    while now < end {
        if sampled() {
            t.outdate(at, now, calm(), false);
        }
        SHOT.take();
        now += t.look(now, yes, go).unwrap_or(INTERVAL).max(ms(1));
    }
    assert!((10..=36).contains(&GRABS.get()), "{} a minute", GRABS.get());

    // A second layout before the read: read where the plate lies now.
    open()?;
    t.outdate(at, t0, calm(), false);
    t.want.borrow_mut().as_mut().expect("owed").plate = [9, 9, 9, 9];
    drop_moved(&ui, host.hwnd(), &host.tree, &host.lighting, 2., 0);
    let plate = t.want.borrow().as_ref().expect("owed").plate;
    assert_eq!(plate, [0, 0, 672, 408]);
    t.clear_sample();

    BEHIND.take();
    GAME_CHECK.set(None);
    FAKE.set(false);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A big panel's own page change that cannot be cut from the read: the old picture stays until
/// the new one is in (it blinked away and came up again from nothing), and goes if none may come.
#[test]
fn a_panels_old_picture_stays_until_the_new_one_is_in() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let host = plate_host(&ui, Some(tint::Surface::PANEL))?;
    let t = newest();
    let mut r = RECT::default();
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowRect(host.hwnd(), &mut r)? };
    let at = [r.left, r.top, 672, 408];
    let cut = Cut {
        hwnd: host.hwnd(),
        origin: [r.left, r.top],
        scale: 2.,
        ..Cut::proof(at)
    };
    upload(&ui, &t, vec![128; 672 * 408 * 4], [672, 408], 2., cut)?;
    let t0 = Instant::now();
    let later = t0 + BIG_REST;
    let yes = |_: HWND| true;
    SHOT.take();
    GRABS.set(0);
    t.outdate(at, t0, calm(), true);
    assert!(sampled(), "the old picture stays");
    assert!(t.look(t0 + LOOK, yes, || Some(true)).is_some());
    assert!(sampled() && GRABS.get() == 0, "too soon to read");
    assert_eq!(t.look(later, yes, || Some(true)), None);
    assert!(sampled() && GRABS.get() == 1, "the new one is in");
    // Refused (camera, capture, sharing): the old one does not stay for good.
    t.outdate(at, t0, calm(), true);
    assert_eq!(t.look(later, yes, || Some(false)), None);
    assert!(!sampled() && t.want.borrow().is_none());
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A page change resizes a big panel's plate. Over pixels already read it is cut again, with
/// nothing read and so nothing hidden from a capture; another window behind, or a plate that
/// left the read, is owed a new one (or the panel stayed frosted until it was closed).
#[test]
fn a_page_change_cuts_the_kept_read_again() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let mut host = plate_host(&ui, Some(tint::Surface::PANEL))?;
    host.sample_now()?;
    newest().want.take();
    assert!(sampled());
    SHOWN.set(true);
    let page = |host: &crate::Host, width: u32| {
        let mut page = host.tree.clone();
        page.width = width;
        page
    };
    let width = |t: &Tune| t.sample.borrow().as_ref().map(|p| p.at[2]);
    GRABS.set(0);
    // Narrower, wider again and narrower while the last cut still fades in.
    for w in [276, 336, 306] {
        host.set_tree(page(&host, w))?;
        let t = newest();
        assert_eq!(width(&t), Some(w as i32 * 2), "cut for its new size");
        assert!(t.want.borrow().is_none());
        // The old cut stays under the new one until that is in (no motion: none to wait for).
        let under = t.fading.borrow().is_some();
        if w == 276 {
            assert_eq!(under, !crate::input::feel().instant);
        }
        let mut affinity = 1;
        // SAFETY: this test's own hidden window.
        unsafe { GetWindowDisplayAffinity(host.hwnd(), &mut affinity)? };
        assert_eq!((GRABS.get(), affinity), (0, 0), "nothing read");
    }
    // Another window behind it now: the kept read is not true any more.
    BEHIND.set(vec![(1, [0, 0, 9000, 9000])]);
    // Twice: the retaken picture is still a big panel's.
    for w in [276, 306] {
        host.set_tree(page(&host, w))?;
        let t = newest();
        assert!(!t.pictured() && t.want.borrow().is_some(), "owed");
        SHOT.take();
        t.look(Instant::now() + LOOK * 40, |_| true, || Some(true));
        assert_eq!(t.sample.borrow().as_ref().map(|p| p.small), Some(false));
        t.want.take();
        BEHIND.set(vec![(2, [0, 0, 9000, 9000])]);
    }
    SHOWN.set(false);
    BEHIND.take();
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A read that fails before the reveal (the privacy check not there yet) is owed, not dropped:
/// a menu once opened solid and stayed so.
#[test]
fn a_read_that_fails_at_the_reveal_is_tried_again() -> Result<()> {
    let ui = Ui::new_proof()?;
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let host = plate_host(&ui, Some(tint::Surface::Menus))?;
    // Not faked yet: the read hands out nothing.
    host.sample_now()?;
    let t = newest();
    assert!(!sampled() && t.want.borrow().is_some(), "owed");
    FAKE.set(true);
    // (The first look sees the made-up windows behind; the second finds them at rest.)
    for i in [2, 4] {
        SHOT.take();
        t.look(Instant::now() + LOOK * i, |_| true, || Some(true));
    }
    t.want.take();
    assert!(sampled(), "clear glass after all");
    BEHIND.take();
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// An open pop-up whose plate is mounted again: at another size its picture is owed again, and
/// a read already owed moves to the new plate, also when that has another corner.
#[test]
fn a_remounted_pop_up_gets_its_picture_back() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let mut host = plate_host(&ui, Some(tint::Surface::Menus))?;
    host.sample_now()?;
    // (Something flying on the real desktop may owe a second read at once.)
    newest().want.take();
    assert!(sampled());
    SHOWN.set(true);
    // Another window came behind it too, so the kept read is of no use.
    BEHIND.set(vec![(1, [0, 0, 9000, 9000])]);
    let mut small = host.tree.clone();
    small.width -= 60;
    small.paint = Paint::Rect {
        argb: 0x40172648,
        radius: 14.,
        border: None,
    };
    host.set_tree(small)?;
    let t = newest();
    assert!(!t.pictured(), "a picture is never stretched");
    let plate = t.want.borrow().as_ref().map(|w| w.plate);
    assert_eq!(plate.map(|p| [p[2], p[3]]), Some([552, 408]), "owed again");

    host.remount_plates()?;
    let new = newest();
    assert!(!Rc::ptr_eq(&t, &new) && t.want.borrow().is_none());
    assert!(new.want.borrow().is_some(), "still owed");
    assert!(new.maker.borrow().is_some(), "and can be read again later");
    SHOT.take();
    GRABS.set(0);
    new.look(Instant::now() + LOOK * 2, |_| true, || Some(true));
    assert_eq!(GRABS.get(), 1);
    let sample = new.sample.borrow();
    let sprite = &sample.as_ref().expect("read once more").sprite;
    let mask = sprite.Brush()?.cast::<CompositionMaskBrush>()?.Mask()?;
    let outline = new.mask.as_ref().expect("an outline").cast()?;
    assert_eq!(mask, outline, "cut to the new corner");

    BEHIND.take();
    SHOWN.set(false);
    GAME_CHECK.set(None);
    FAKE.set(false);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A list of cards in one window is read once, not once per card.
#[test]
fn the_cards_of_a_window_share_the_later_read() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    tint::draw_as(Some(tint::Surface::Menus));
    let card = |key| -> Result<Node> {
        let rect = Paint::Rect {
            argb: 0x40172648,
            radius: 20.,
            border: None,
        };
        Ok(Node::leaf(336, 60, rect)?
            .keyed(key)
            .material(Style::default()))
    };
    let list = Node::leaf(336, 204, Paint::Empty)?
        .keyed(1)
        .with_children(vec![
            (0, 0, card(2)?),
            (0, 70, card(3)?),
            (0, 140, card(4)?),
        ])?;
    let host = ui.host(crate::Kind::Bar, &list, 200, false)?;
    let cards = placed(host.hwnd(), &host.tree, &host.lighting, 2., 0);
    assert_eq!(cards.len(), 3);
    let t0 = Instant::now();
    for (t, at) in &cards {
        let cut = Cut {
            hwnd: host.hwnd(),
            small: true,
            scale: 2.,
            ..Cut::proof(*at)
        };
        upload(&ui, t, vec![128; 672 * 120 * 4], [672, 120], 2., cut)?;
        t.outdate(*at, t0, calm(), false);
    }
    GRABS.set(0);
    for (t, _) in &cards {
        t.look(t0 + LOOK, |_| true, || Some(true));
        assert!(t.sample.borrow().is_some());
    }
    assert_eq!(GRABS.get(), 1);
    guard_wait(Duration::ZERO);
    assert!(SHOT.with_borrow(Option::is_none), "no pixels are kept");
    GAME_CHECK.set(None);
    FAKE.set(false);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A stripe behind a plate stays at its screen x while the plate grows, moves and shrinks: the
/// plate is a window onto the kept read, with nothing read again. `GLASS_PROOF_DIR` keeps
/// five frames of the growth.
#[test]
fn a_resize_never_moves_what_is_seen_through_the_plate() -> Result<()> {
    use crate::{Input, diagnostics::Observer};
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    tint::draw_as(Some(tint::Surface::PANEL));
    let tree = |x: u32, y: u32, w: u32, h: u32| -> Result<Node> {
        let fill = Paint::Rect {
            argb: 0x10ffffff,
            radius: 24.,
            border: None,
        };
        let plate = Node::leaf(w, h, fill)?.keyed(2).material(Style::default());
        Node::leaf(440, 300, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(x, y, plate)])
    };
    let (small, large) = (tree(100, 90, 200, 80)?, tree(60, 30, 300, 220)?);
    let mut host = ui.host(crate::Kind::Bar, &small, 200, false)?;
    let mut r = RECT::default();
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowRect(host.hwnd(), &mut r)? };
    let s = host.scale();
    // 30 DIP wide, inside the small plate, centred on 195 DIP.
    let at = |dip: f32| (dip * s) as i32;
    STRIPE.set(Some([r.left + at(180.), r.left + at(210.)]));
    host.sample_now()?;
    newest().want.take();
    assert!(newest().pictured());
    SHOWN.set(true);
    GRABS.set(0);
    let m = crate::Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut observer = Observer::proof(&host)?;
    let keep = std::env::var_os("GLASS_PROOF_DIR").map(std::path::PathBuf::from);
    for (name, to) in [("grow", &large), ("shrink", &small)] {
        host.animate_tree(to.clone(), m)?;
        // (width of the plate, centre of the stripe) frame by frame.
        let (mut seen, start) = (Vec::new(), Instant::now());
        let mut kept = 0;
        while start.elapsed() < Duration::from_millis(700) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(3))?;
            let since = start.elapsed();
            observer.inspect(None, 4096, |w, h, px| {
                let row = at(130.) as usize * w as usize * 4;
                let pixel = |x: i32| &px[row + x as usize * 4..][..4];
                let wide = (0..w as i32).filter(|&x| pixel(x)[3] > 100).count();
                let lum = |x: i32| pixel(x)[..3].iter().map(|v| f32::from(*v)).sum::<f32>();
                let across = at(150.)..at(240.);
                let (lo, hi) = across.clone().fold((f32::MAX, 0f32), |(lo, hi), x| {
                    (lo.min(lum(x)), hi.max(lum(x)))
                });
                let lit: Vec<i32> = across.filter(|&x| lum(x) > (lo + hi) / 2.).collect();
                let centre = lit.iter().sum::<i32>() as f32 / lit.len().max(1) as f32;
                let solid = (at(150.)..at(240.)).all(|x| pixel(x)[3] > 200);
                seen.push((wide, centre, hi - lo, solid));
                if let Some(dir) = keep.as_ref().filter(|_| name == "grow")
                    && kept < 5
                    && since >= Duration::from_millis([0, 40, 90, 170, 600][kept])
                {
                    let _ = bmp(&dir.join(format!("resize-{kept}.bmp")), w, h, px);
                    kept += 1;
                }
            })?;
        }
        for (wide, centre, contrast, solid) in &seen {
            assert!(
                *solid && *contrast > 100. && (centre - 195. * s).abs() <= 2.,
                "{name}: {wide} {centre} {contrast} {solid}: {seen:?}"
            );
        }
        let widths = seen.iter().map(|f| f.0);
        let (least, most) = (widths.clone().min(), widths.max());
        assert!(
            least < Some(at(220.) as usize) && most > Some(at(280.) as usize),
            "{name}: no frame in flight: {seen:?}"
        );
    }
    let mut affinity = 1;
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowDisplayAffinity(host.hwnd(), &mut affinity)? };
    assert_eq!((GRABS.get(), affinity), (0, 0), "nothing read");
    STRIPE.set(None);
    SHOWN.set(false);
    BEHIND.take();
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A plate that slides (itself or a layer above it) is a window onto what is behind: a stripe
/// there stays at its screen x from the first frame. `GLASS_PROOF_DIR` keeps frames of it.
#[test]
fn a_slide_never_carries_what_is_seen_through_the_plate() -> Result<()> {
    use crate::{Input, diagnostics::Observer};
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    tint::draw_as(Some(tint::Surface::PANEL));
    let fill = Paint::Rect {
        argb: 0x10ffffff,
        radius: 24.,
        border: None,
    };
    let plate = Node::leaf(300, 220, fill)?
        .keyed(2)
        .material(Style::default());
    let tree = Node::leaf(440, 300, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(60, 30, plate)])?;
    let host = ui.host(crate::Kind::Bar, &tree, 200, false)?;
    let mut r = RECT::default();
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowRect(host.hwnd(), &mut r)? };
    let s = host.scale();
    let at = |dip: f32| (dip * s) as i32;
    STRIPE.set(Some([r.left + at(180.), r.left + at(210.)]));
    host.sample_now()?;
    newest().want.take();
    let m = crate::Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut observer = Observer::proof(&host)?;
    let keep = std::env::var_os("GLASS_PROOF_DIR").map(std::path::PathBuf::from);
    // The plate's own layer, then the one above it.
    for (name, id) in [("own", 2), ("above", 1)] {
        host.arrive(id, [60., 0.], m)?;
        let (mut seen, start, mut kept) = (Vec::new(), Instant::now(), 0);
        while start.elapsed() < Duration::from_millis(700) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(3))?;
            let since = start.elapsed();
            observer.inspect(None, 4096, |w, h, px| {
                let row = at(130.) as usize * w as usize * 4;
                let pixel = |x: i32| &px[row + x as usize * 4..][..4];
                let left = (0..w as i32).find(|&x| pixel(x)[3] > 100).unwrap_or(0);
                let lum = |x: i32| pixel(x)[..3].iter().map(|v| f32::from(*v)).sum::<f32>();
                // (Only where the plate is: it starts 60 DIP to the right.)
                let across = at(150.)..at(240.);
                let drawn = across.clone().filter(|&x| pixel(x)[3] > 200);
                let (lo, hi) = drawn.clone().fold((f32::MAX, 0f32), |(lo, hi), x| {
                    (lo.min(lum(x)), hi.max(lum(x)))
                });
                let lit: Vec<i32> = drawn.filter(|&x| lum(x) > (lo + hi) / 2.).collect();
                let centre = lit.iter().sum::<i32>() as f32 / lit.len().max(1) as f32;
                seen.push((left, centre, hi - lo));
                if let Some(dir) = keep.as_ref()
                    && kept < 4
                    && since >= Duration::from_millis([20, 60, 120, 600][kept])
                {
                    let _ = bmp(&dir.join(format!("slide-{name}-{kept}.bmp")), w, h, px);
                    kept += 1;
                }
            })?;
        }
        // The frames where the whole stripe lies under the plate.
        let whole: Vec<_> = seen.iter().filter(|f| f.0 > 0 && f.0 < at(165.)).collect();
        assert!(
            whole.iter().any(|f| f.0 > at(70.)),
            "{name}: no frame in flight: {seen:?}"
        );
        for (left, centre, contrast) in whole {
            assert!(
                *contrast > 100. && (centre - 195. * s).abs() <= 2.,
                "{name}: {left} {centre} {contrast}: {seen:?}"
            );
        }
    }
    STRIPE.set(None);
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// A title bar behind changes colour with the focus and nothing restacks: once it has settled,
/// one new read crosses over the old one.
#[test]
fn a_focus_change_behind_is_read_again_once_it_settled() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    FRONT.set(1);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let host = plate_host(&ui, Some(tint::Surface::Menus))?;
    host.sample_now()?;
    let t = newest();
    t.want.take();
    if let Some(p) = t.sample.borrow_mut().as_mut() {
        p.behind = vec![(1, [0, 0, 9000, 9000])];
    }
    SHOT.take();
    GRABS.set(0);
    let t0 = Instant::now();
    // Between two windows that do not show through the plate: nothing.
    if let Some(p) = t.sample.borrow_mut().as_mut() {
        p.front = 5;
    }
    FRONT.set(6);
    t.refocus(t0);
    t.refocus(t0 + SETTLE);
    assert_eq!(GRABS.get(), 0);
    if let Some(p) = t.sample.borrow_mut().as_mut() {
        p.front = 1;
    }
    // The panel itself takes the focus from the window behind.
    FRONT.set(99);
    t.refocus(t0);
    assert_eq!(GRABS.get(), 0, "its title bar is still changing");
    t.refocus(t0 + SETTLE);
    assert_eq!(GRABS.get(), 1);
    assert!(sampled(), "never without a picture");
    let wide = |t: &Tune| {
        let p = t.sample.borrow();
        p.as_ref()
            .is_some_and(|p| p.span[2] > p.at[2] || p.span[3] > p.at[3])
    };
    assert!(wide(&t), "read again with what lies round the plate");
    assert_eq!(t.fading.borrow().is_some(), !crate::input::feel().instant);
    t.refocus(t0 + SETTLE * 3);
    assert_eq!(GRABS.get(), 1, "once");
    FRONT.set(0);
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// The second read after windows flew crosses over the first, never up from nothing again.
#[test]
fn the_second_read_crosses_over_the_first() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let host = plate_host(&ui, Some(tint::Surface::Menus))?;
    host.sample_now()?;
    let t = newest();
    t.want.take();
    let at = t.sample.borrow().as_ref().map(|p| p.at).expect("read");
    let t0 = Instant::now();
    t.outdate(at, t0, calm(), false);
    let mut want = t.want.take().expect("owed");
    SHOT.take();
    t.retake(&want, t0, false).expect("first read");
    let first = t.sample.borrow().as_ref().map(|p| p.sprite.clone());
    (want.again, want.next) = (true, t0);
    t.want.replace(Some(want));
    SHOT.take();
    assert_eq!(t.look(t0, |_| true, || Some(true)), None);
    let sample = t.sample.borrow();
    let p = sample.as_ref().expect("a picture");
    assert!(first.is_some_and(|f| f != p.sprite) && p.arriving.is_none());
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// Any share of the backdrop left out shows that much of the window behind, sharp.
#[test]
fn a_live_plate_blurs_all_of_what_is_behind() -> Result<()> {
    let ui = Ui::new_proof()?;
    for surface in [tint::Surface::Dock, tint::Surface::Menus] {
        for liquid in [0, 50, 100] {
            tint::force_liquid(Some(liquid));
            let _host = plate_host(&ui, Some(surface))?;
            let t = newest();
            let body = t.body_visual.as_ref().expect("a backdrop");
            assert_eq!(body.Opacity()?, 1., "{surface:?} {liquid}");
        }
    }
    tint::force_liquid(None);
    tint::draw_as(None);
    Ok(())
}
/// No answer from the privacy check is not a refusal: the picture stays owed a moment, and
/// nothing is read without one.
#[test]
fn an_owed_picture_waits_for_a_late_privacy_check() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    GAME_CHECK.set(Some((Instant::now() + Duration::from_secs(60), false)));
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let host = plate_host(&ui, Some(tint::Surface::Menus))?;
    host.sample_now()?;
    let t = newest();
    newest().want.take();
    let at = t.sample.borrow().as_ref().map(|p| p.at).expect("read");
    let t0 = Instant::now();
    t.outdate(at, t0, calm(), false);
    GRABS.set(0);
    assert_eq!(t.look(t0 + LOOK, |_| true, || None), Some(LOOK));
    assert_eq!((GRABS.get(), t.want.borrow().is_some()), (0, true));
    assert_eq!(t.look(t0 + EXPECT, |_| true, || None), None);
    assert_eq!((GRABS.get(), t.want.borrow().is_some()), (0, false));
    FAKE.set(false);
    GAME_CHECK.set(None);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// Premultiplied BGRA over mid grey, as a top-down bitmap.
#[cfg(test)]
fn bmp(path: &std::path::Path, w: u32, h: u32, px: &[u8]) -> std::io::Result<()> {
    let mut out = b"BM".to_vec();
    for v in [54 + px.len() as u32, 0, 54, 40, w, h.wrapping_neg()] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1, 0, 32, 0]);
    out.extend([0; 24]);
    for p in px.as_chunks::<4>().0 {
        let under = |c: u8| c.saturating_add(((255 - u32::from(p[3])) * 90 / 255) as u8);
        out.extend([under(p[0]), under(p[1]), under(p[2]), 255]);
    }
    std::fs::write(path, out)
}
/// One read serves the tone and the rim, and it is not kept past the next wait.
#[test]
fn the_tone_and_the_rim_share_one_read() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    let host = plate_host(&ui, Some(tint::Surface::Menus))?;
    tint::force_lens(Some((75, true)));
    GRABS.set(0);
    let mut r = RECT::default();
    // SAFETY: this test's own hidden window.
    unsafe { GetWindowRect(host.hwnd(), &mut r)? };
    let rect = [r.left, r.top, r.right - r.left, r.bottom - r.top];
    let light = look_at(rect, 2.).expect("fake pixels");
    assert!((light - 0.502).abs() < 0.01, "{light}");
    host.sample_now()?;
    assert!(newest().pictured());
    assert_eq!(GRABS.get(), 1, "one read");
    look_at(rect, 2.);
    guard_wait(Duration::ZERO);
    assert!(
        SHOT.with_borrow(Option::is_none),
        "no desktop pixels are kept"
    );
    tint::force_lens(Some((0, false)));
    assert_eq!(look_at(rect, 2.), None, "Reduce transparency reads nothing");
    FAKE.set(false);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
/// The real desktop: a card of our own over a background window of our own, held for
/// `SEAM_REC` (a capture script) to photograph that one rectangle. No input, no focus, and
/// nothing read is saved by this process.
#[test]
#[ignore = "shows two of its own windows for a few seconds; GLASS_LIVE_LENS=1 SEAM_REC SEAM_NAME"]
fn live_seam() -> Result<()> {
    use crate::{Input, Kind};
    assert!(!glass_sys::desktop::game_holds_screen());
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let (rec, name) = (var("SEAM_REC"), var("SEAM_NAME"));
    let g: u8 = var("SEAM_G").parse().unwrap_or(100);
    let dark = var("SEAM_DARK") == "1";
    tint::load();
    assert!(
        tint::lens_sample(),
        "the owner's switch is off: nothing is read"
    );
    tint::force_liquid(Some(g));
    let ui = Ui::new()?;
    let rect = |w, h, argb| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb,
                radius: 0.,
                border: None,
            },
        )
    };
    let mut parts = vec![
        (0, 0, rect(560, 360, 0xffffffff)?),
        (300, 0, rect(260, 360, 0xff14181f)?),
        (0, 250, rect(300, 110, 0xff2f7de1)?),
        (60, 250, rect(50, 110, 0xffe8a03c)?),
        (0, 96, rect(560, 3, 0xffd0342c)?),
        (64, 0, rect(3, 360, 0xff111111)?),
    ];
    for i in 0..14 {
        let line = "Fix what the re-test still found on the";
        parts.push((
            8,
            4 + 24 * i,
            ui.label(line, 15., 400, 290, false, 0xff101010)?,
        ));
        let line = "batch has eight writers and three checks";
        parts.push((
            304,
            12 + 24 * i,
            ui.label(line, 15., 400, 250, false, 0xfff2f2f2)?,
        ));
    }
    if var("SEAM_PLAIN") == "1" {
        parts = vec![
            (0, 0, rect(560, 360, 0xffffffff)?),
            (250, 0, rect(310, 360, 0xff000000)?),
        ];
    }
    let back = Node::leaf(560, 360, Paint::Empty)?.with_children(parts)?;
    let (fill, ink) = if dark {
        (0x40171e2b, 0xffffffff)
    } else {
        (0x40f6f9fe, 0xff0c1016)
    };
    // A card, a pill, or a big panel (`SEAM_PLATE`).
    let kind = var("SEAM_PLATE");
    let (cw, ch) = match kind.as_str() {
        "pill" => (340, 44),
        "panel" => (380, 260),
        _ => (340, 220),
    };
    let card = Node::leaf(
        cw,
        ch,
        Paint::Rect {
            argb: fill,
            radius: if kind == "pill" { 22. } else { 28. },
            border: None,
        },
    )?
    .keyed(2)
    .material(Style {
        squircle: true,
        wash: fill & 0xffffff,
        ..Default::default()
    });
    let card = if kind == "pill" {
        card.with_children(vec![(
            96,
            12,
            ui.label("Under the Stars", 15., 600, 220, false, ink)?,
        )])?
    } else {
        card.with_children(vec![
            (
                96,
                24,
                ui.label("Under the Stars", 18., 600, 220, false, ink)?,
            ),
            (
                96,
                52,
                ui.label("Jawad - Under the Stars", 13., 400, 220, false, ink)?,
            ),
            (
                20,
                180,
                ui.label("Up next: Queue", 13., 600, 200, false, ink)?,
            ),
        ])?
    };
    let wait = |host: &crate::Host, ms: u64| -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            demand();
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(12))?;
        }
        Ok(())
    };
    tint::draw_as(None);
    let mut under = ui.host(Kind::Bar, &back, 200, true)?;
    under.place([200, 300], 0., 0)?;
    under.show_inactive()?;
    demand();
    wait(&under, 900)?;
    assert!(allowed(), "sampling unavailable");
    // (The Dock's plate takes no screen picture: its rim is the live one.)
    tint::draw_as(Some(if var("SEAM_LIVE") == "1" {
        tint::Surface::Dock
    } else {
        if kind == "panel" {
            tint::Surface::PANEL
        } else {
            tint::Surface::Menus
        }
    }));
    let mut over = ui.host(Kind::Bar, &card, 200, true)?;
    over.place([360, 420], 28., 0)?;
    over.show_inactive()?;
    eprintln!("picture up: {}", sampled());
    wait(&over, 900)?;
    let mut shot = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &rec])
        .args([
            "-Name", &name, "-X", "300", "-Y", "360", "-W", "800", "-H", "560",
        ])
        .args(["-Seconds", "0.2", "-Fps", "5", "-Cols", "1", "-Scale", "1"])
        .spawn()
        .expect("the capture script");
    while shot.try_wait().expect("capture").is_none() {
        wait(&over, 100)?;
    }
    eprintln!("picture still up: {}", sampled());
    tint::force_liquid(None);
    tint::draw_as(None);
    Ok(())
}

/// This process: (private bytes, handles, threads). Counts only.
#[cfg(test)]
fn held_now() -> (usize, u32, u32) {
    use windows::Win32::System::{Diagnostics::ToolHelp::*, Threading::GetCurrentProcessId};
    let memory = glass_sys::sample().expect("memory").private_commit;
    let handles = glass_sys::handle_count().expect("handles");
    let mut threads = 0;
    // SAFETY: a snapshot of our own, closed here; the entry is sized.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).expect("snapshot");
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut more = Thread32First(snap, &mut entry).is_ok();
        while more {
            threads += u32::from(entry.th32OwnerProcessID == GetCurrentProcessId());
            more = Thread32Next(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    (memory, handles, threads)
}

#[test]
fn fifty_opens_and_closes_end_where_they_started() -> Result<()> {
    let ui = Ui::new_proof()?;
    FAKE.set(true);
    tint::force_liquid(Some(100));
    tint::force_lens(Some((75, true)));
    let kept = plate_host(&ui, Some(tint::Surface::Apps))?;
    let round = || -> Result<()> {
        // A pop-up: read, read again over it, fade, close.
        let pop = plate_host(&ui, Some(tint::Surface::Menus))?;
        pop.sample_now()?;
        newest().reread(Instant::now());
        pop.clear_lens();
        drop(pop);
        // A kept panel: read and parked.
        kept.sample_now()?;
        kept.drop_lens();
        for _ in 0..3 {
            crate::Input::pump(&mut [])?;
            crate::Input::wait(&kept, Duration::from_millis(5))?;
        }
        Ok(())
    };
    // (The first rounds fill the caches.)
    for _ in 0..20 {
        round()?;
    }
    let before = held_now();
    for _ in 0..50 {
        round()?;
    }
    let after = held_now();
    eprintln!("private, handles, threads: {before:?} -> {after:?}");
    assert!(after.0 < before.0 + 6_000_000, "private bytes");
    assert!(after.1 < before.1 + 12, "handles");
    assert!(after.2 < before.2 + 3, "threads");
    FAKE.set(false);
    tint::force_liquid(None);
    tint::force_lens(None);
    tint::draw_as(None);
    Ok(())
}
