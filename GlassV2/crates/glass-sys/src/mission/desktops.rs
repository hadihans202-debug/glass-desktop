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
        let mut verified = false;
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
                if desktop == current
                    && shell
                        .IsWindowOnCurrentVirtualDesktop(w.hwnd)
                        .is_ok_and(|v| v.as_bool())
                {
                    verified = true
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
        verified.then_some(Self {
            ids,
            current,
            windows,
        })
    }
    /// The only allowed commands are the standard Windows desktop shortcuts.
    /// Public MoveWindowToDesktop is not a foreign-window migration interface.
    pub fn choose(&self, owner: HWND, index: usize) -> Result<()> {
        let Some((ids, current)) = order() else {
            return Err(E_INVALIDARG.into());
        };
        if current != self.current || ids != self.ids || index > ids.len() || index == current {
            return Err(E_INVALIDARG.into());
        }
        let mut keys = vec![];
        let mut push = |key, up, extended| {
            let mut flags = if up {
                KEYEVENTF_KEYUP
            } else {
                Default::default()
            };
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY
            }
            keys.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: key,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
        };
        let add = index == ids.len();
        let key = if add {
            VK_D
        } else if index < current {
            VK_LEFT
        } else {
            VK_RIGHT
        };
        push(VK_LWIN, false, true);
        push(VK_CONTROL, false, false);
        for _ in 0..if add { 1 } else { index.abs_diff(current) } {
            push(key, false, !add);
            push(key, true, !add)
        }
        push(VK_CONTROL, true, false);
        push(VK_LWIN, true, true);
        // SAFETY: validate ownership, current desktop, focus and physical modifiers
        // immediately before one balanced batch. Never hold keys across a sleep.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(owner, Some(&mut pid));
            if pid != std::process::id()
                || manager()?.GetWindowDesktopId(owner)? != ids[current]
                || GetForegroundWindow() != owner
                || ![VK_LWIN, VK_RWIN, VK_MENU, VK_SHIFT, VK_CONTROL, key]
                    .iter()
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

#[test]
fn rejects_stale_ambiguous_and_zero_ids() {
    let a = GUID::from_u128(1);
    let b = GUID::from_u128(2);
    assert_eq!(validate(&[a, b], b), Some(1));
    assert_eq!(validate(&[a], b), None);
    assert_eq!(validate(&[a, a], a), None);
    assert_eq!(validate(&[a, GUID::default()], a), None)
}
