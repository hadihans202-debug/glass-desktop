//! The public Virtual Desktop Manager supplies window membership. Explorer's
//! read-only cache is only an ordering hint and must agree with COM.
use super::*;
use windows::{
    Win32::{
        System::{Com::*, Registry::*},
        UI::{
            HiDpi::*,
            Shell::{IVirtualDesktopManager, VirtualDesktopManager},
        },
    },
    core::{GUID, PCWSTR},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Display {
    pub origin: [i32; 2],
    pub size: [u32; 2],
}
unsafe extern "system" fn visit(
    mon: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> windows::core::BOOL {
    let mut r = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut x, mut y) = (96, 96);
    // SAFETY: synchronous enumeration borrows the caller's Vec until it returns.
    unsafe {
        if GetMonitorInfoW(mon, &mut r).as_bool()
            && GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok()
        {
            let r = r.rcMonitor;
            let size = [
                (r.right - r.left).max(0) as u32 * 96 / x.max(1),
                (r.bottom - r.top).max(0) as u32 * 96 / y.max(1),
            ];
            if size[0] >= 480 && size[1] >= 420 {
                (&mut *(data.0 as *mut Vec<Display>)).push(Display {
                    origin: [r.left, r.top],
                    size,
                });
            }
        }
    }
    true.into()
}
pub fn displays() -> Result<Vec<Display>> {
    let mut out: Vec<Display> = Vec::new();
    // SAFETY: callback cannot outlive the Vec and receives no display pixels.
    unsafe {
        EnumDisplayMonitors(None, None, Some(visit), LPARAM((&raw mut out) as isize)).ok()?;
    }
    out.sort_by_key(|d| d.origin != [0, 0]);
    Ok(out)
}
#[derive(Clone)]
pub struct Mini {
    pub desktop: usize,
    pub screen: [i32; 2],
    /// Normalized to a 1000 × 1000 virtual canvas.
    pub bounds: [u32; 4],
}
#[derive(Clone)]
pub struct Strip {
    pub ids: Vec<GUID>,
    pub current: usize,
    pub windows: Vec<Mini>,
}
fn read(name: PCWSTR) -> Option<Vec<GUID>> {
    let mut ids = [GUID::default(); 128];
    let mut bytes = size_of_val(&ids) as u32;
    // SAFETY: bounded, aligned binary output. No registry writes or private COM interfaces.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops"),
            name,
            RRF_RT_REG_BINARY,
            None,
            Some(ids.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
    }
    let len = bytes as usize;
    if len == 0 || !len.is_multiple_of(size_of::<GUID>()) {
        return None;
    }
    Some(ids.get(..len / size_of::<GUID>())?.to_vec())
}
fn validate(ids: &[GUID], current: GUID) -> Option<usize> {
    if ids
        .iter()
        .enumerate()
        .any(|(i, id)| *id == GUID::default() || ids[..i].contains(id))
    {
        return None;
    }
    ids.iter().position(|v| *v == current)
}
pub(super) fn order() -> Option<(Vec<GUID>, usize)> {
    let [current] = *read(w!("CurrentVirtualDesktop"))?.as_slice() else {
        return None;
    };
    let ids = read(w!("VirtualDesktopIDs"))?;
    let index = validate(&ids, current)?;
    Some((ids, index))
}
fn manager() -> Result<IVirtualDesktopManager> {
    // SAFETY: called on the initialized worker or UI apartment.
    unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }
}
impl Strip {
    pub fn count(&self) -> usize {
        self.ids.len()
    }
    pub fn load() -> Option<Self> {
        let (ids, current) = order()?;
        let shell = manager().ok()?;
        let mut windows = vec![];
        let (mut verified, mut wrong) = (false, false);
        for w in crate::desktop::windows().ok()? {
            if w.minimized || w.pid == std::process::id() {
                continue;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: read only geometry and desktop membership. No titles or screens copied.
            unsafe {
                let Ok(id) = shell.GetWindowDesktopId(w.hwnd) else {
                    continue;
                };
                let Some(desktop) = ids.iter().position(|v| *v == id) else {
                    continue;
                };
                if shell
                    .IsWindowOnCurrentVirtualDesktop(w.hwnd)
                    .is_ok_and(|v| v.as_bool())
                {
                    if desktop == current {
                        verified = true
                    } else {
                        wrong = true
                    }
                }
                if !GetMonitorInfoW(
                    MonitorFromWindow(w.hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut info,
                )
                .as_bool()
                {
                    continue;
                }
                let r = info.rcMonitor;
                let screen = [r.left, r.top];
                if windows
                    .iter()
                    .filter(|v: &&Mini| v.desktop == desktop && v.screen == screen)
                    .count()
                    >= 8
                {
                    continue;
                }
                let b = w.bounds;
                let unit = |x: i32, width: i32| {
                    ((x as f32 / width.max(1) as f32).clamp(0., 1.) * 1000.) as u32
                };
                let bounds = [
                    unit(b.left - r.left, r.right - r.left),
                    unit(b.top - r.top, r.bottom - r.top),
                    unit(b.right - b.left, r.right - r.left),
                    unit(b.bottom - b.top, r.bottom - r.top),
                ];
                windows.push(Mini {
                    desktop,
                    screen,
                    bounds,
                });
            }
        }
        agrees(verified, wrong).then_some(Self {
            ids,
            current,
            windows,
        })
    }
    /// The only allowed commands are the standard Windows desktop shortcuts.
    /// Public MoveWindowToDesktop is not a foreign-window migration interface.
    /// Call it after Mission Control is hidden: Windows keeps no desktop for a tool window.
    pub fn choose(&self, index: usize) -> Result<()> {
        let Some((ids, current)) = order() else {
            return Err(E_INVALIDARG.into());
        };
        if current != self.current || ids != self.ids || index > ids.len() || index == current {
            return Err(E_INVALIDARG.into());
        }
        let chord = chord(ids.len(), current, index);
        let keys: Vec<_> = chord
            .iter()
            .map(|&(key, up, extended)| {
                let mut flags = if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                };
                if extended {
                    flags |= KEYEVENTF_EXTENDEDKEY
                }
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: key,
                            dwFlags: flags,
                            ..Default::default()
                        },
                    },
                }
            })
            .collect();
        // SAFETY: check the physical modifiers and keys immediately before one balanced batch
        // of by-value inputs. Never hold keys across a sleep.
        unsafe {
            if !chord
                .iter()
                .map(|c| c.0)
                .chain([VK_RWIN, VK_MENU, VK_SHIFT])
                .all(|k| GetAsyncKeyState(i32::from(k.0)) >= 0)
            {
                return Err(E_ACCESSDENIED.into());
            }
            if SendInput(&keys, size_of::<INPUT>() as i32) != keys.len() as u32 {
                return Err(E_FAIL.into());
            }
        }
        Ok(())
    }
}
/// The strip is hidden only when the order is proven wrong (a window listed elsewhere is on
/// this desktop), not on an empty desktop, where nothing can prove it.
fn agrees(verified: bool, wrong: bool) -> bool {
    verified || !wrong
}
/// Win+Ctrl+Left/Right, one arrow per step, or Win+Ctrl+D for `index == count` (New desktop):
/// (key, up, extended).
fn chord(count: usize, current: usize, index: usize) -> Vec<(VIRTUAL_KEY, bool, bool)> {
    let add = index == count;
    let key = if add {
        VK_D
    } else if index < current {
        VK_LEFT
    } else {
        VK_RIGHT
    };
    let mut keys = vec![(VK_LWIN, false, true), (VK_CONTROL, false, false)];
    for _ in 0..if add { 1 } else { index.abs_diff(current) } {
        keys.extend([(key, false, !add), (key, true, !add)]);
    }
    keys.extend([(VK_CONTROL, true, false), (VK_LWIN, true, true)]);
    keys
}

#[test]
fn an_empty_desktop_keeps_the_strip() {
    assert!(agrees(false, false), "no window can prove anything");
    assert!(agrees(true, true));
    assert!(!agrees(false, true));
}
#[test]
fn new_desktop_is_win_ctrl_d_and_a_jump_is_one_arrow_a_step() {
    let pressed = |keys: Vec<(VIRTUAL_KEY, bool, bool)>| -> Vec<VIRTUAL_KEY> {
        keys.into_iter().filter(|k| !k.1).map(|k| k.0).collect()
    };
    assert_eq!(pressed(chord(2, 0, 2)), [VK_LWIN, VK_CONTROL, VK_D]);
    assert_eq!(
        pressed(chord(3, 2, 0)),
        [VK_LWIN, VK_CONTROL, VK_LEFT, VK_LEFT]
    );
    assert_eq!(chord(3, 0, 1).len(), 6, "every key goes up again");
}
#[test]
fn rejects_stale_ambiguous_and_zero_ids() {
    let a = GUID::from_u128(1);
    let b = GUID::from_u128(2);
    assert_eq!(validate(&[a, b], b), Some(1));
    assert_eq!(validate(&[a], b), None);
    assert_eq!(validate(&[a, a], a), None);
    assert_eq!(validate(&[a, GUID::default()], a), None)
}
