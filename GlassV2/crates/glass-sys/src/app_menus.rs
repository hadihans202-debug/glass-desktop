//! Read the active app's existing menus without invoking or expanding them.
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::Result,
};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Menu {
    pub label: String,
    pub enabled: bool,
    pub children: Vec<Menu>,
    pub command: Option<Command>,
}

fn label(name: &str) -> String {
    let mut out = String::new();
    let mut it = name
        .split('\t')
        .next()
        .unwrap_or_default()
        .chars()
        .take(256)
        .peekable();
    while let Some(c) = it.next() {
        if c == '&' && it.next_if_eq(&'&').is_none() {
            continue;
        }
        if !c.is_control() {
            out.push(c)
        }
    }
    out.trim().to_owned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    hwnd: isize,
    pid: u32,
    thread: u32,
}
impl Target {
    pub(crate) fn capture() -> Option<Self> {
        // SAFETY: copy the identity before our popup borrows keyboard focus.
        unsafe {
            let h = GetForegroundWindow();
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(h, Some(&mut pid));
            (thread != 0 && pid != 0 && pid != std::process::id()).then_some(Self {
                hwnd: h.0 as isize,
                pid,
                thread,
            })
        }
    }
    fn window(self) -> HWND {
        HWND(self.hwnd as _)
    }
    fn valid(self) -> bool {
        let mut pid = 0;
        // SAFETY: query a borrowed handle. Discard stale or disabled windows.
        unsafe {
            GetWindowThreadProcessId(self.window(), Some(&mut pid)) == self.thread
                && pid == self.pid
                && IsWindowVisible(self.window()).as_bool()
                && windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(self.window())
                    .as_bool()
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Command {
    target: Target,
    kind: Kind,
}
#[derive(Clone, PartialEq, Eq)]
enum Kind {
    Native {
        menu: isize,
        index: u32,
        id: u32,
        label: String,
    },
    Expand(i32, String),
    Window(u32),
}
fn native(target: Target, menu: HMENU, depth: u8, left: &mut usize) -> Vec<Menu> {
    let mut out = Vec::new();
    if menu.is_invalid() || depth == 0 {
        return out;
    }
    // SAFETY: borrowed handles only, bounded UTF-16 buffer. A disappearing
    // window yields a failed query, never an invocation.
    unsafe {
        for i in 0..GetMenuItemCount(Some(menu)).clamp(0, 128) as u32 {
            if *left == 0 {
                break;
            }
            *left -= 1;
            let mut name = [0u16; 256];
            let count = GetMenuStringW(menu, i, Some(&mut name), MF_BYPOSITION);
            if count <= 0 {
                continue;
            }
            let raw = String::from_utf16_lossy(&name[..count as usize]);
            let mut label = label(&raw);
            if !label.is_empty()
                && let Some((_, shortcut)) = raw.split_once('\t')
            {
                let shortcut: String = shortcut
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(40)
                    .collect();
                if !shortcut.is_empty() {
                    label.push_str("    ");
                    label.push_str(&shortcut)
                }
            }
            if label.is_empty() {
                continue;
            }
            let flags = GetMenuState(menu, i, MF_BYPOSITION);
            let enabled = flags & (MF_DISABLED.0 | MF_GRAYED.0) == 0;
            let sub = GetSubMenu(menu, i as i32);
            let children = if enabled {
                native(target, sub, depth - 1, left)
            } else {
                vec![]
            };
            let id = GetMenuItemID(menu, i as i32);
            let command =
                (enabled && sub.is_invalid() && id > 0 && id <= u16::MAX as u32).then(|| Command {
                    target,
                    kind: Kind::Native {
                        menu: menu.0 as isize,
                        index: i,
                        id,
                        label: label.clone(),
                    },
                });
            let enabled = command.is_some() || !children.is_empty();
            out.push(Menu {
                label,
                enabled,
                children,
                command,
            });
        }
    }
    out
}
fn automation(target: Target, expand: Option<(i32, &str)>) -> Result<Vec<Menu>> {
    let hwnd = target.window();
    // SAFETY: MTA worker, finite provider timeouts. Read the first menu bar's
    // own items only. Never query document text, value or invoke patterns.
    unsafe {
        let ui: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        ui.SetConnectionTimeout(400)?;
        ui.SetTransactionTimeout(400)?;
        let root = ui.ElementFromHandle(hwnd)?;
        let kind = |id: UIA_CONTROLTYPE_ID| {
            ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(id.0))
        };
        let bar = root.FindFirst(TreeScope_Descendants, &kind(UIA_MenuBarControlTypeId)?)?;
        let items = bar.FindAll(TreeScope_Children, &kind(UIA_MenuItemControlTypeId)?)?;
        let mut out = Vec::new();
        for i in 0..items.Length()?.min(32) {
            let item = items.GetElement(i)?;
            let title = item.CurrentName()?.to_string();
            let label = title
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect::<String>();
            if label.is_empty() || !item.CurrentIsEnabled()?.as_bool() {
                continue;
            }
            let Ok(pattern) = item.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            ) else {
                continue;
            };
            if let Some((index, name)) = expand {
                if i == index
                    && label == name
                    && Target::capture() == Some(target)
                    && target.valid()
                {
                    pattern.Expand()?;
                    break;
                }
            } else {
                out.push(Menu {
                    label: label.clone(),
                    enabled: true,
                    command: Some(Command {
                        target,
                        kind: Kind::Expand(i, label),
                    }),
                    children: vec![],
                });
            }
        }
        Ok(out)
    }
}

fn window_commands(target: Target) -> Vec<Menu> {
    let h = target.window();
    // SAFETY: inspect only the current window's supported controls.
    let (style, zoomed) = unsafe {
        (
            WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32),
            IsZoomed(h).as_bool(),
        )
    };
    let mut rows = Vec::new();
    let mut add = |label: &str, code| {
        rows.push(Menu {
            label: label.into(),
            enabled: true,
            command: Some(Command {
                target,
                kind: Kind::Window(code),
            }),
            children: vec![],
        })
    };
    if style.contains(WS_MINIMIZEBOX) {
        add("Minimize", SC_MINIMIZE)
    }
    if zoomed {
        add("Restore", SC_RESTORE)
    } else if style.contains(WS_MAXIMIZEBOX) {
        add("Maximize", SC_MAXIMIZE)
    }
    if style.contains(WS_SYSMENU) {
        add("Window menu", SC_KEYMENU)
    }
    rows
}
fn native_rows(target: Target) -> Vec<Menu> {
    // SAFETY: no invocation. Query only the captured app's menu.
    native(target, unsafe { GetMenu(target.window()) }, 3, &mut 192)
}
pub(crate) fn read(target: Target) -> Vec<Menu> {
    if !target.valid() {
        return vec![];
    }
    let mut menus = native_rows(target);
    if menus.is_empty() {
        menus = automation(target, None).unwrap_or_default()
    }
    let rows = window_commands(target);
    if menus.iter().all(|m| !m.enabled) {
        return rows;
    }
    if !rows.is_empty() {
        menus.push(Menu {
            label: "Window controls".into(),
            enabled: true,
            children: rows,
            command: None,
        })
    }
    menus
}
fn available(items: &[Menu], cmd: &Command) -> bool {
    items
        .iter()
        .any(|m| m.enabled && (m.command.as_ref() == Some(cmd) || available(&m.children, cmd)))
}
impl Command {
    /// Only called from an explicit click after Glass returns foreground focus.
    pub fn invoke(self) {
        let target = self.target;
        if Target::capture() != Some(target) || !target.valid() {
            return;
        }
        let h = target.window();
        // SAFETY: re-read the owning menu and enabled ancestors at activation.
        // Send only scalar command IDs, never keys, pointers or typed text.
        unsafe {
            let (msg, arg, value) = match &self.kind {
                Kind::Native {
                    menu, index, id, ..
                } => {
                    if !available(&native_rows(target), &self) {
                        return;
                    }
                    let mut info = MENUINFO {
                        cbSize: std::mem::size_of::<MENUINFO>() as u32,
                        fMask: MIM_STYLE,
                        ..Default::default()
                    };
                    if GetMenuInfo(HMENU(*menu as _), &mut info).is_err() {
                        return;
                    }
                    if info.dwStyle.contains(MNS_NOTIFYBYPOS) {
                        (WM_MENUCOMMAND, *index, *menu)
                    } else {
                        (WM_COMMAND, *id, 0)
                    }
                }
                Kind::Window(code) => {
                    if !available(&window_commands(target), &self) {
                        return;
                    }
                    (
                        WM_SYSCOMMAND,
                        *code,
                        if *code == SC_KEYMENU { 32 } else { 0 },
                    )
                }
                Kind::Expand(index, name) => {
                    let _ = automation(target, Some((*index, name)));
                    return;
                }
            };
            if Target::capture() == Some(target) && target.valid() {
                let _ = PostMessageW(Some(h), msg, WPARAM(arg as usize), LPARAM(value));
            }
        }
    }
}

#[test]
#[ignore = "read-only foreground app, never invoke"]
fn live_menu_discovery() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let _worker = crate::status::Worker::new()?;
    let target = Target::capture().ok_or("no external foreground")?;
    let items = read(target);
    fn count(rows: &[Menu]) -> usize {
        rows.iter()
            .filter(|m| m.enabled)
            .map(|m| usize::from(m.command.is_some()) + count(&m.children))
            .sum()
    }
    let actions = count(&items);
    eprintln!(
        "menu_rows={} actions={actions} window_controls={}",
        items.len(),
        window_commands(target).len()
    );
    assert!(actions > 0);
    Ok(())
}
#[test]
fn clean_labels() {
    assert_eq!(label("&File\tAlt+F"), "File");
    assert_eq!(label("Save && E&xit"), "Save & Exit");
    assert_eq!(label("&&&"), "&");
}

#[test]
fn commands_require_enabled_ancestors_and_same_window() {
    let target = Target {
        hwnd: 7,
        pid: 2,
        thread: 3,
    };
    let command = Command {
        target,
        kind: Kind::Native {
            menu: 4,
            index: 0,
            id: 13,
            label: "Open".into(),
        },
    };
    let mut tree = [Menu {
        enabled: true,
        children: vec![Menu {
            enabled: true,
            command: Some(command.clone()),
            ..Default::default()
        }],
        ..Default::default()
    }];
    assert!(available(&tree, &command));
    tree[0].enabled = false;
    assert!(!available(&tree, &command));
    tree[0].enabled = true;
    tree[0].children[0].enabled = false;
    assert!(!available(&tree, &command));
    tree[0].children[0].enabled = true;
    let mut stale = command;
    stale.target.pid += 1;
    assert!(!available(&tree, &stale));
}
