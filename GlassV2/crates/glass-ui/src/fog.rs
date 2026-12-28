//! Fog you can wipe: soft white puffs round the edges of a panel's plate, behind its words
//! and controls. A rub clears the puffs under the pointer; they come back by themselves. All
//! keyframes on the compositor: nothing runs while nobody rubs. The caller decides when there
//! is fog (the switch, the weather, solid glass, Energy Saver, a game).
use crate::{Host, Node, Paint};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
use windows::{
    Foundation::TimeSpan,
    UI::Composition::*,
    core::{Interface, Result, h},
};
use windows_numerics::{Vector2, Vector3};

/// How far into the panel a puff may reach (DIP): its words start past this or lie over
/// its faint rim.
const DEPTH: f32 = 36.;
/// A puff is this much longer along its edge than it is deep, so neighbours run into one bank.
const LONG: f32 = 1.8;
/// A rub clears the puffs whose middle is this near (DIP; along the edge [`LONG`] times it).
const REACH: f32 = 28.;
/// Gone for this long, then back over [`RETURN`].
const STAY: f32 = 3000.;
const RETURN: f32 = 5000.;
/// The most the fog covers, on dark and on light glass (two puffs overlap).
const DARK: f32 = 0.22;
const LIGHT: f32 = 0.30;
const BLOB: u32 = 64;

#[derive(Clone, Copy)]
struct Puff {
    /// A point on the panel's outline, as a share of its size: it follows a resize.
    rel: [f32; 2],
    /// From there to the puff's middle, inwards (DIP).
    off: [f32; 2],
    /// Half the width and height: the smaller one is its reach from the edge.
    half: [f32; 2],
    /// Of the most a puff covers.
    weight: f32,
}
impl Puff {
    fn middle(&self, [w, h]: [f32; 2]) -> [f32; 2] {
        [self.rel[0] * w + self.off[0], self.rel[1] * h + self.off[1]]
    }
}
/// The same puffs for the same size, every time.
fn puffs([w, h]: [f32; 2]) -> Vec<Puff> {
    let round = 2. * (w + h);
    let n = ((round / 44.).round() as u32).clamp(8, 40);
    let dice = |i: u32, salt: u32| {
        let x = (i * 31 + salt).wrapping_mul(2_654_435_761);
        (x >> 22) as f32 / 1024.
    };
    (0..n)
        .map(|i| {
            let along = (i as f32 + dice(i, 7) * 0.6) / n as f32 * round;
            let inset = dice(i, 11) * 8.;
            let (rel, off) = if along < w {
                ([along / w, 0.], [0., inset])
            } else if along < w + h {
                ([1., (along - w) / h], [-inset, 0.])
            } else if along < 2. * w + h {
                ([(2. * w + h - along) / w, 1.], [0., -inset])
            } else {
                ([0., ((round - along) / h).max(0.)], [inset, 0.])
            };
            Puff {
                rel,
                off,
                half: {
                    let deep = 18. + dice(i, 13) * (DEPTH - 8. - 18.);
                    if off[0] == 0. && rel[0] != 0. || along < w {
                        [deep * LONG, deep]
                    } else {
                        [deep, deep * LONG]
                    }
                },
                weight: 0.5 + dice(i, 17) * 0.25,
            }
        })
        .collect()
}
/// The puffs a rub at `at` (DIP in the plate) clears.
fn near(puffs: &[Puff], size: [f32; 2], at: [f32; 2]) -> impl Iterator<Item = usize> {
    puffs.iter().enumerate().filter_map(move |(i, p)| {
        let [x, y] = p.middle(size);
        // Measured as if the puff were round.
        let deep = p.half[0].min(p.half[1]);
        let d = ((x - at[0]) * deep / p.half[0]).hypot((y - at[1]) * deep / p.half[1]);
        (d <= REACH).then_some(i)
    })
}
/// One soft round spot, white, premultiplied.
fn blob() -> std::sync::Arc<[u8]> {
    let mut pixels = Vec::with_capacity((BLOB * BLOB * 4) as usize);
    let at = |i: u32| (2. * i as f32 + 1.) / BLOB as f32 - 1.;
    for y in 0..BLOB {
        for x in 0..BLOB {
            let d2 = (at(x).powi(2) + at(y).powi(2)).min(1.);
            let a = (255. * (1. - d2).powi(2)).round() as u8;
            pixels.extend([a; 4]);
        }
    }
    pixels.into()
}
/// Where the node `id` lies in the tree's content (DIP).
fn origin(n: &Node, id: usize, from: [u32; 2], index: &mut usize) -> Option<[u32; 2]> {
    let mine = n.id(*index);
    *index += 1;
    let at = [from[0] + n.x, from[1] + n.y];
    if mine == id {
        return Some(at);
    }
    n.children.iter().find_map(|c| origin(c, id, at, index))
}

pub struct Fog {
    plate: ContainerVisual,
    group: ContainerVisual,
    puffs: Vec<(Puff, SpriteVisual, f32)>,
    /// When each puff was last rubbed: a rub that goes on restarts it now and then only.
    rubbed: RefCell<Vec<Option<Instant>>>,
    origin: [f32; 2],
    scale: f32,
}
impl Fog {
    /// One group of puffs on the plate `plate` (its layer id), above its glass and below
    /// everything on it. `size`: the plate's (DIP). Drop it to clear the air.
    pub fn attach(host: &Host, plate: usize, size: [f32; 2]) -> Result<Fog> {
        if !size.iter().all(|v| (1. ..=8192.).contains(v)) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let v = host.layer(plate)?.clone();
        let c = v.Compositor()?;
        let s = host.scale();
        let picture = Node::leaf(
            BLOB,
            BLOB,
            Paint::Image {
                width: BLOB,
                height: BLOB,
                bgra: blob(),
            },
        )?;
        // One picture and one brush for every puff.
        let brush = c.CreateSurfaceBrushWithSurface(&host.ui.raster(&picture, 1.)?)?;
        brush.SetStretch(CompositionStretch::Fill)?;
        let group = c.CreateContainerVisual()?;
        group.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
        // The plate's own rounded outline, which follows its size.
        if let Some((outline, _)) = host.geometry.get(&plate) {
            group.SetClip(&c.CreateGeometricClipWithGeometry(outline)?)?;
        }
        let most = if glass_sys::theme::apps_light() {
            LIGHT
        } else {
            DARK
        };
        let motion = crate::input::feel();
        let mut made = Vec::new();
        for (i, puff) in puffs(size).into_iter().enumerate() {
            let sprite = c.CreateSpriteVisual()?;
            sprite.SetBrush(&brush)?;
            let [a, b] = puff.half;
            sprite.SetSize(Vector2::new(2. * a * s, 2. * b * s))?;
            sprite.SetRelativeOffsetAdjustment(Vector3::new(puff.rel[0], puff.rel[1], 0.))?;
            sprite.SetOffset(Vector3::new(
                (puff.off[0] - a) * s,
                (puff.off[1] - b) * s,
                0.,
            ))?;
            let alpha = most * puff.weight;
            sprite.SetOpacity(alpha)?;
            if !motion.instant {
                // In from the edges; reduce motion: all at once, no stagger.
                let (ms, delay) = if motion.fade {
                    (150., 0.)
                } else {
                    (600., (i % 9) as f32 * 30.)
                };
                let a = c.CreateScalarKeyFrameAnimation()?;
                a.InsertKeyFrame(0., 0.)?;
                a.InsertKeyFrameWithEasingFunction(1., alpha, &crate::Curve::Out.easing(&c)?)?;
                a.SetDuration(crate::effects::time(ms, motion))?;
                a.SetDelayTime(TimeSpan {
                    Duration: (delay * 10_000.) as i64,
                })?;
                a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
                sprite.StartAnimation(h!("Opacity"), &a)?;
            }
            group.Children()?.InsertAtTop(&sprite)?;
            made.push((puff, sprite, alpha));
        }
        // Under the first layer that lies on the plate, over the plate's own glass.
        let children = v.Children()?;
        let mut first = None;
        let each = children.First()?;
        while each.HasCurrent()? && first.is_none() {
            let child = each.Current()?;
            let on_it = |l: &ContainerVisual| l.cast::<Visual>().is_ok_and(|l| l == child);
            if host.layers().any(on_it) {
                first = Some(child);
            }
            each.MoveNext()?;
        }
        match first {
            Some(above) => children.InsertBelow(&group, &above)?,
            None => children.InsertAtTop(&group)?,
        }
        let at = origin(&host.tree, plate, [0, 0], &mut 0).unwrap_or_default();
        Ok(Fog {
            plate: v,
            group,
            rubbed: RefCell::new(vec![None; made.len()]),
            puffs: made,
            origin: at.map(|v| v as f32),
            scale: s,
        })
    }
    /// A rub at `at` (`Input::position`): the puffs under it clear in 120 ms (150 ms fade with
    /// reduce motion), stay clear 3 s and are back 5 s later.
    pub fn wipe(&self, at: [f32; 2]) -> Result<()> {
        let size = self.plate.Size()?;
        let size = [size.X / self.scale, size.Y / self.scale];
        let at = [at[0] - self.origin[0], at[1] - self.origin[1]];
        let puffs: Vec<Puff> = self.puffs.iter().map(|p| p.0).collect();
        let now = Instant::now();
        let mut rubbed = self.rubbed.borrow_mut();
        for i in near(&puffs, size, at) {
            if rubbed[i].is_some_and(|t| now.duration_since(t) < Duration::from_millis(200)) {
                continue;
            }
            rubbed[i] = Some(now);
            let (_, sprite, alpha) = &self.puffs[i];
            let c = sprite.Compositor()?;
            let motion = crate::input::feel();
            let clear = if motion.fade || motion.instant {
                150.
            } else {
                120.
            };
            let whole = clear + STAY + RETURN;
            let linear = c.CreateLinearEasingFunction()?;
            // (No first key: it starts from what is showing.)
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(clear / whole, 0., &linear)?;
            a.InsertKeyFrameWithEasingFunction((clear + STAY) / whole, 0., &linear)?;
            a.InsertKeyFrameWithEasingFunction(1., *alpha, &linear)?;
            a.SetDuration(TimeSpan {
                Duration: (whole * 10_000.) as i64,
            })?;
            sprite.StartAnimation(h!("Opacity"), &a)?;
        }
        Ok(())
    }
}
impl Drop for Fog {
    fn drop(&mut self) {
        // (A plate that mounted again already let it go.)
        if let Ok(children) = self.plate.Children() {
            let _ = children.Remove(&self.group);
        }
        let _ = self.group.Close();
    }
}

#[test]
fn puffs_stay_at_the_edges_and_a_rub_takes_only_the_near_ones() {
    for size in [[360., 600.], [420., 780.], [200., 90.], [2000., 1200.]] {
        let all = puffs(size);
        assert!((8..=40).contains(&all.len()), "{}", all.len());
        for p in &all {
            let [x, y] = p.middle(size);
            let edge = x.min(y).min(size[0] - x).min(size[1] - y);
            let deep = p.half[0].min(p.half[1]);
            assert!(edge + deep <= DEPTH + 0.01, "{size:?}: {edge} {deep}");
        }
        let rub = all[3].middle(size);
        let hit: Vec<usize> = near(&all, size, rub).collect();
        assert!(hit.contains(&3) && hit.len() < all.len() / 2, "{hit:?}");
        for (i, p) in all.iter().enumerate() {
            let [x, y] = p.middle(size);
            let far = (x - rub[0]).hypot(y - rub[1]) > REACH * LONG;
            assert!(!(far && hit.contains(&i)), "{i}");
        }
        if size[1] > 200. {
            let middle = [size[0] / 2., size[1] / 2.];
            assert_eq!(near(&all, size, middle).count(), 0);
        }
    }
    let blob = blob();
    assert_eq!(blob[..4], [0; 4]);
    assert!(blob[(32 * BLOB as usize + 32) * 4] > 240);
}
#[test]
fn fog_lies_between_the_glass_and_the_words_and_leaves_nothing_behind() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let word = Node::leaf(
        40,
        20,
        Paint::Rect {
            argb: u32::MAX,
            radius: 0.,
            border: None,
        },
    )?
    .keyed(3);
    let plate = Node::leaf(
        360,
        200,
        Paint::Rect {
            argb: 0x8017_2648,
            radius: 24.,
            border: None,
        },
    )?
    .keyed(2)
    .with_children(vec![(40, 40, word)])?;
    let root = Node::leaf(380, 220, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(10, 10, plate)])?;
    let host = ui.host(crate::Kind::Bar, &root, 100, false)?;
    let children = || host.layer(2)?.Children();
    let was = children()?.Count()?;
    let fog = Fog::attach(&host, 2, [360., 200.])?;
    assert_eq!(children()?.Count()?, was + 1);
    assert_eq!(fog.origin, [10., 10.]);
    // The word's layer stays on top.
    let each = children()?.First()?;
    let mut order = Vec::new();
    while each.HasCurrent()? {
        order.push(each.Current()?);
        each.MoveNext()?;
    }
    let group: Visual = fog.group.cast()?;
    let word: Visual = host.layer(3)?.cast()?;
    let place = |v: &Visual| order.iter().position(|o| o == v);
    assert!(place(&group) < place(&word), "behind the words");
    let [x, y] = fog.puffs[0].0.middle([360., 200.]);
    fog.wipe([x + 10., y + 10.])?;
    assert!(fog.rubbed.borrow()[0].is_some());
    assert!(fog.rubbed.borrow().iter().any(Option::is_none), "only near");
    drop(fog);
    assert_eq!(children()?.Count()?, was);
    assert!(Fog::attach(&host, 99, [360., 200.]).is_err());
    Ok(())
}
/// The picture to judge the look by (`GLASS_FOG_PNG` = a folder): the real puffs, blended as
/// the compositor blends them, on a plate over a bright and over a dark window.
#[test]
fn fog_picture() -> Result<()> {
    let Some(dir) = std::env::var_os("GLASS_FOG_PNG") else {
        return Ok(());
    };
    let ui = crate::Ui::new_proof()?;
    let (pw, ph, m, k) = (360u32, 420u32, 20u32, 2u32);
    let (w, h) = (pw + 2 * m, ph + 2 * m);
    let rect = |w, h, argb, radius| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb,
                radius,
                border: None,
            },
        )
    };
    for (name, back, tint, ink, most) in [
        (
            "light-on-bright",
            0xffdc_e8f4u32,
            0x99f4_f4f8u32,
            0xff1c_1d23u32,
            LIGHT,
        ),
        (
            "light-on-dark",
            0xff20_2838,
            0x99f4_f4f8,
            0xff1c_1d23,
            LIGHT,
        ),
        (
            "dark-on-bright",
            0xffdc_e8f4,
            0xb017_1a24,
            0xffff_ffff,
            DARK,
        ),
        ("dark-on-dark", 0xff20_2838, 0xb017_1a24, 0xffff_ffff, DARK),
    ] {
        let base = rect(w, h, back, 0.)?.with_children(vec![(m, m, rect(pw, ph, tint, 24.)?)])?;
        let mut px = ui.offscreen(&base, 100 * k)?;
        for p in puffs([pw as f32, ph as f32]) {
            let [cx, cy] = p.middle([pw as f32, ph as f32]);
            for y in 0..h * k {
                for x in 0..w * k {
                    let at = [
                        (x as f32 + 0.5) / k as f32 - m as f32,
                        (y as f32 + 0.5) / k as f32 - m as f32,
                    ];
                    // The plate's rounded outline clips the fog, as the compositor does.
                    let out = |v: f32, side: u32| (24. - v).max(v - (side as f32 - 24.)).max(0.);
                    let inside = at[0] >= 0.
                        && at[1] >= 0.
                        && at[0] < pw as f32
                        && at[1] < ph as f32
                        && out(at[0], pw).hypot(out(at[1], ph)) <= 24.;
                    let d2 =
                        ((at[0] - cx) / p.half[0]).powi(2) + ((at[1] - cy) / p.half[1]).powi(2);
                    if !inside || d2 >= 1. {
                        continue;
                    }
                    let a = most * p.weight * (1. - d2).powi(2);
                    let i = ((y * w * k + x) * 4) as usize;
                    for v in &mut px[i..i + 4] {
                        *v = (f32::from(*v) * (1. - a) + 255. * a).round() as u8;
                    }
                }
            }
        }
        // The words lie over the fog.
        let mut lines = Vec::new();
        for (i, text) in ["Wi-Fi", "Bluetooth", "Focus", "Battery 82%"]
            .iter()
            .enumerate()
        {
            let line = ui.label(text, 17., 500, 300, false, ink)?;
            lines.push((m + 20, m + 20 + i as u32 * 90, line));
        }
        let words = Node::leaf(w, h, Paint::Empty)?.with_children(lines)?;
        let over = ui.offscreen(&words, 100 * k)?;
        for (under, top) in px
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(over.as_chunks::<4>().0)
        {
            let keep = 255 - u32::from(top[3]);
            for (v, t) in under.iter_mut().zip(top) {
                *v = (u32::from(*t) + u32::from(*v) * keep / 255).min(255) as u8;
            }
        }
        let path = std::path::Path::new(&dir).join(format!("fog-{name}.png"));
        crate::diagnostics::png(&path, w * k, h * k, px)?;
    }
    Ok(())
}
