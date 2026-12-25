//! Live desktop file actions. Everything goes through the shell (IFileOperation),
//! so Windows shows its own progress, conflicts and Undo. Trash only ever recycles.
//! Fixture and preview runs never call these: `perform` is inert unless `live`.
mod paste;
use crate::{Act, Result};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
};
use windows::{
    Win32::Foundation::HANDLE,
    Win32::{
        System::{Com::*, Ole::*},
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

pub fn desktop_dir() -> Result<PathBuf> {
    // SAFETY: the shell returns a COM string, freed after copying.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        Ok(PathBuf::from(s?))
    }
}
/// "New folder", "New folder (2)", … like Explorer.
pub fn unique(dir: &Path, base: &str, ext: &str) -> PathBuf {
    (1..10_000)
        .map(|i| {
            let name = if i == 1 {
                base.to_owned()
            } else {
                format!("{base} ({i})")
            };
            dir.join(format!("{name}{ext}"))
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{base} ({}){ext}", std::process::id())))
}
/// Create on the owner's Desktop, then open its name for typing (best effort).
pub fn new_item(dir: &Path, folder: bool) -> Result<PathBuf> {
    let path = create(dir, folder)?;
    for _ in 0..10 {
        if edit_name(&path).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(path)
}
/// The next free "New folder" / "New Text Document.txt" in `dir`.
pub fn create(dir: &Path, folder: bool) -> Result<PathBuf> {
    Ok(if folder {
        let p = unique(dir, "New folder", "");
        std::fs::create_dir(&p)?;
        p
    } else {
        let p = unique(dir, "New Text Document", ".txt");
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)?;
        p
    })
}
/// Select the new item in the desktop's own view in rename mode (Raymond Chen's recipe).
fn edit_name(path: &Path) -> Result<()> {
    // SAFETY: COM calls on this STA; the PIDL is freed on every path.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let mut hwnd = 0;
        let desktop = windows::Win32::System::Variant::VARIANT::from(CSIDL_DESKTOP as i32);
        let none = windows::Win32::System::Variant::VARIANT::default();
        let disp =
            windows.FindWindowSW(&desktop, &none, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = disp
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let pidl = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
        if pidl.is_null() {
            return Err("item".into());
        }
        let r = view.SelectItem(
            ILFindLastID(pidl),
            (SVSI_EDIT.0
                | SVSI_SELECT.0
                | SVSI_DESELECTOTHERS.0
                | SVSI_ENSUREVISIBLE.0
                | SVSI_FOCUSED.0) as u32,
        );
        ILFree(Some(pidl));
        Ok(r?)
    }
}
fn operation(flags: FILEOPERATION_FLAGS) -> Result<IFileOperation> {
    // SAFETY: STA COM object owned by this call chain.
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOperationFlags(flags)?;
        Ok(op)
    }
}
fn item(path: &Path) -> Result<IShellItem> {
    // SAFETY: absolute path string copied by the shell.
    Ok(unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)? })
}
/// Files on the clipboard (Explorer's Copy or Cut) onto the Desktop. Returns false
/// when the clipboard holds no files.
pub fn paste(dir: &Path) -> Result<bool> {
    // SAFETY: OLE scoped to this call; every clipboard object is released by its owner type.
    unsafe {
        OleInitialize(None)?;
        let result = (|| -> Result<bool> {
            use windows::Win32::System::DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard,
            };
            let sequence = GetClipboardSequenceNumber();
            let data = OleGetClipboard()?;
            let files = FORMATETC {
                cfFormat: 15, // CF_HDROP
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            if data.QueryGetData(&files).is_err() {
                return Ok(false);
            }
            let effect = FORMATETC {
                cfFormat: windows::Win32::System::DataExchange::RegisterClipboardFormatW(w!(
                    "Preferred DropEffect"
                )) as u16,
                ..files
            };
            let mut cut = false;
            if let Ok(mut m) = data.GetData(&effect) {
                let g = m.u.hGlobal;
                let p = windows::Win32::System::Memory::GlobalLock(g) as *const u32;
                cut = !p.is_null() && *p & 2 != 0; // DROPEFFECT_MOVE
                let _ = windows::Win32::System::Memory::GlobalUnlock(g);
                ReleaseStgMedium(&mut m);
            }
            // Confirm only a completed, non-aborted operation.
            let (count, pending) = data.GetData(&files).map_or((0, None), |mut m| {
                let n = DragQueryFileW(HDROP(m.u.hGlobal.0), u32::MAX, None);
                let pending = paste::Pending::capture(dir, HDROP(m.u.hGlobal.0), n, cut);
                ReleaseStgMedium(&mut m);
                (n, pending)
            });
            let op = operation(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?;
            let dest = item(dir)?;
            if cut {
                op.MoveItems(&data, &dest)?
            } else {
                op.CopyItems(&data, &dest)?
            }
            op.PerformOperations()?;
            if op.GetAnyOperationsAborted()?.as_bool() {
                return Ok(false);
            }
            // Lock before comparing, so another copy cannot race the clear.
            if cut && sequence != 0 && OpenClipboard(None).is_ok() {
                if GetClipboardSequenceNumber() == sequence {
                    let _ = EmptyClipboard();
                }
                let _ = CloseClipboard();
            }
            if let Some(receipt) = pending.and_then(paste::Pending::finish)
                && glass_sys::live::confirm_paste(cut, count, move || receipt.undo())
            {
                return Ok(true);
            }
            if count > 0 {
                glass_sys::live::confirm(if cut { "moved" } else { "copied" }, count, vec![], 0);
            }
            Ok(true)
        })();
        OleUninitialize();
        result
    }
}
/// To the Recycle Bin only. If an item can't be recycled (too big, no bin on that
/// drive) Windows asks first (nuke warning) instead of deleting it for good.
pub fn recycle(path: &Path) -> Result<()> {
    let op =
        operation(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE)?;
    // SAFETY: one shell item, performed synchronously on this STA.
    unsafe {
        op.DeleteItem(&item(path)?, None)?;
        op.PerformOperations()?;
        if op.GetAnyOperationsAborted()?.as_bool() {
            return Err("trash cancelled".into());
        }
    }
    Ok(())
}
/// Snap the desktop icons to the grid (Mac's Clean Up).
pub fn clean_up() -> Result<()> {
    let list = crate::corners::desktop_list().ok_or("no desktop")?;
    crate::corners::send(list, 0x1016, 5, 0, 200); // LVM_ARRANGE, LVA_SNAPTOGRID
    Ok(())
}
pub fn open(path: &Path) -> Result<()> {
    Ok(glass_sys::desktop::dock::shell::open_file(path)?)
}
pub(crate) fn launch(target: &str) -> Result<()> {
    // SAFETY: fixed URIs and executables named in this file; no arguments.
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if r.0 as usize <= 32 {
        return Err("launch".into());
    }
    Ok(())
}
/// Run `f` on its own STA worker (shell dialogs and long copies never block the UI);
/// the result arrives on the returned channel.
pub fn worker(
    f: impl FnOnce() -> Result<bool> + Send + 'static,
) -> Receiver<std::result::Result<bool, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // SAFETY: balanced with CoUninitialize below on this thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let _ = tx.send(f().map_err(|e| e.to_string()));
        // SAFETY: matches the CoInitializeEx above.
        unsafe { CoUninitialize() };
    });
    rx
}
/// Run an action for real when `live`; preview and fixture runs only name it.
/// The answer is false for actions another part owns.
pub fn perform(act: Act, live: bool) -> Receiver<std::result::Result<bool, String>> {
    if !live {
        println!("{act:?} (preview: not run)");
        let (tx, rx) = channel();
        let _ = tx.send(Ok(true));
        return rx;
    }
    worker(move || match act {
        // Elevated, new Desktop items would belong to Administrators (V1 L253).
        Act::NewFolder | Act::NewFile | Act::Paste
            if glass_sys::lyrics_server::script::elevated() == Some(true) =>
        {
            Err("not while Glass runs as administrator".into())
        }
        Act::NewFolder | Act::NewFile => {
            new_item(&desktop_dir()?, act == Act::NewFolder).map(|_| true)
        }
        Act::Paste => paste(&desktop_dir()?),
        Act::CleanUp => clean_up().map(|_| true),
        Act::Display => launch("ms-settings:display").map(|_| true),
        Act::Storage => launch("ms-settings:storagesense").map(|_| true),
        Act::Battery => launch("ms-settings:batterysaver").map(|_| true),
        Act::Updates => launch("ms-settings:windowsupdate").map(|_| true),
        Act::Store => launch("ms-windows-store:").map(|_| true),
        Act::Tasks => launch("taskmgr.exe").map(|_| true),
        Act::DeviceManager => launch("devmgmt.msc").map(|_| true),
        // SAFETY: plain system call, no arguments.
        Act::Lock => unsafe { windows::Win32::System::Shutdown::LockWorkStation() }
            .map(|_| true)
            .map_err(Into::into),
        _ => Ok(false),
    })
}
/// Explorer opened on the folder with the file selected.
/// Drags a desktop file out. Copy, move or link, as Explorer and V1 allow: copy only would
/// leave a "- Copy" behind when it is let go over the desktop again.
pub fn drag_out(owner: windows::Win32::Foundation::HWND, file: &Path) {
    use windows::Win32::System::{Com::IDataObject, Ole::*};
    // SAFETY: OLE scoped to this call; the shell's own data object for the item.
    unsafe {
        if !file.is_absolute() || OleInitialize(None).is_err() {
            return;
        }
        let _ =
            SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(file.as_os_str()), None)
                .and_then(|item| item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
                .and_then(|data| {
                    let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
                    SHDoDragDrop(Some(owner), &data, None, allowed)
                });
        OleUninitialize();
    }
}
/// Explorer's desktop view: a child of Progman, or of a WorkerW once a wallpaper moved it.
fn def_view() -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetShellWindow};
    // SAFETY: fixed class lookups; the handles are only queried or posted to.
    unsafe {
        let view = |top| FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), None).ok();
        if let Some(v) = view(GetShellWindow()) {
            return Some(v);
        }
        let mut after = None;
        while let Ok(top) = FindWindowExW(None, after, w!("WorkerW"), None) {
            if let Some(v) = view(top) {
                return Some(v);
            }
            after = Some(top);
        }
        None
    }
}
pub fn icons_shown() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, IsWindowVisible};
    // SAFETY: read-only queries on Explorer's icon list.
    def_view().is_none_or(|view| unsafe {
        FindWindowExW(Some(view), None, w!("SysListView32"), None)
            .map_or(true, |list| IsWindowVisible(list).as_bool())
    })
}
/// Explorer's own View > Show desktop icons (it saves the choice itself). Only on a click.
pub fn toggle_icons() {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{PostMessageW, WM_COMMAND},
    };
    if let Some(view) = def_view() {
        // SAFETY: one fixed command posted to Explorer's desktop view.
        let _ = unsafe { PostMessageW(Some(view), WM_COMMAND, WPARAM(0x7402), LPARAM(0)) };
    }
}
pub fn reveal(path: &Path) -> Result<()> {
    // SAFETY: one PIDL made here and freed after the call.
    unsafe {
        let pidl = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
        if pidl.is_null() {
            return Err("item".into());
        }
        let r = SHOpenFolderAndSelectItems(pidl, None, 0);
        ILFree(Some(pidl));
        Ok(r?)
    }
}

#[test]
fn names_and_inert_preview() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("p7-desktop-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    assert_eq!(unique(&dir, "New folder", ""), dir.join("New folder"));
    std::fs::create_dir(dir.join("New folder"))?;
    std::fs::write(dir.join("New Text Document.txt"), "")?;
    std::fs::write(dir.join("New Text Document (2).txt"), "")?;
    assert_eq!(unique(&dir, "New folder", ""), dir.join("New folder (2)"));
    assert_eq!(
        unique(&dir, "New Text Document", ".txt"),
        dir.join("New Text Document (3).txt")
    );
    // A real create in the temp dir (never the Desktop or its shell view).
    let made = create(&dir, true)?;
    assert_eq!(made, dir.join("New folder (2)"));
    assert!(made.is_dir());
    // Preview never acts, whatever the action.
    for a in [
        Act::NewFolder,
        Act::Paste,
        Act::CleanUp,
        Act::Lock,
        Act::ShutDown,
    ] {
        assert_eq!(perform(a, false).recv()?, Ok(true));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
