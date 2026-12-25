//! The Dock's Trash tile (V1 Dock.cs / DragOut.Trash): the Recycle Bin opened, files dropped
//! on the tile moved into it (undoable), and the Dock's covered-by-a-window test.
use super::*;
use std::{os::windows::ffi::OsStrExt, path::PathBuf};
use windows::core::w;

/// The Recycle Bin in File Explorer.
pub fn open_trash() -> Result<()> {
    // SAFETY: a fixed shell folder name, no arguments or elevation verb.
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("shell:RecycleBinFolder"),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if r.0 as usize <= 32 {
        return Err(E_FAIL.into());
    }
    Ok(())
}
/// `FO_DELETE`'s list: absolute paths that exist, each NUL-ended, then one more NUL.
fn from_list(files: &[PathBuf]) -> Option<Vec<u16>> {
    let mut list: Vec<u16> = vec![];
    for f in files.iter().filter(|f| f.is_absolute() && f.exists()) {
        list.extend(f.as_os_str().encode_wide());
        list.push(0);
    }
    (!list.is_empty()).then(|| {
        list.push(0);
        list
    })
}
/// Each file or folder to the Recycle Bin (undoable from it), on its own thread so the Dock
/// never waits. Windows still warns before anything too big for the bin goes for good.
pub fn recycle(files: Vec<PathBuf>) {
    let Some(list) = from_list(&files) else {
        return;
    };
    std::thread::spawn(move || {
        // Taken first: Undo only puts back bin records from this drop (V1 Confirmations).
        let since = crate::live::filetime_now();
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: windows::core::PCWSTR(list.as_ptr()),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT).0
                as u16,
            ..Default::default()
        };
        // SAFETY: the double-NUL list lives until the synchronous call returns.
        let done = unsafe { SHFileOperationW(&mut op) } == 0 && !op.fAnyOperationsAborted.as_bool();
        if done {
            // The island offers "Moved N items to the Trash · Undo"; a no-op without the bar.
            crate::live::confirm("trash", files.len() as u32, files, since);
        }
    });
}

/// The `CF_HDROP` block for these files (a 20-byte `DROPFILES`, then the wide list).
fn hdrop(files: &[PathBuf]) -> Option<Vec<u8>> {
    let list = from_list(files)?;
    let mut block = vec![0u8; 20];
    block[..4].copy_from_slice(&20u32.to_le_bytes()); // pFiles
    block[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide
    block.extend(list.iter().flat_map(|u| u.to_le_bytes()));
    Some(block)
}
/// Puts files on the clipboard, as File Explorer's Copy does. Only on an explicit pick.
pub fn copy_files(owner: HWND, files: &[PathBuf]) -> Result<()> {
    use windows::Win32::System::{DataExchange::*, Memory::*, Ole::CF_HDROP};
    let bytes = hdrop(files).ok_or(E_INVALIDARG)?;
    // Tests never touch the real clipboard.
    if cfg!(test) {
        return Err(E_ACCESSDENIED.into());
    }
    // SAFETY: the block is filled within its size while locked; the clipboard owns it only
    // once SetClipboardData succeeds, else it is freed here.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let copied = (|| {
            let to = GlobalLock(block);
            if to.is_null() {
                return Err(E_FAIL.into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(block);
            OpenClipboard(Some(owner))?;
            let set = EmptyClipboard()
                .and_then(|()| SetClipboardData(u32::from(CF_HDROP.0), Some(HANDLE(block.0))));
            let _ = CloseClipboard();
            set.map(drop)
        })();
        if copied.is_err() {
            let _ = GlobalFree(Some(block));
        }
        copied
    }
}
/// Empties the Recycle Bin on its own thread; Windows asks to confirm first (V1).
pub fn empty_trash() {
    if cfg!(test) {
        return;
    }
    std::thread::spawn(|| {
        // SAFETY: all drives, no flags: the system's own confirmation and progress.
        let _ = unsafe { SHEmptyRecycleBinW(None, windows::core::PCWSTR::null(), 0) };
    });
}
/// Files dropped on a Dock window (shell drops, WM_DROPFILES): the window is subclassed
/// until this is dropped. `on_drop` gets the screen point (physical px) and the paths.
pub struct Drops {
    hwnd: HWND,
    hook: *mut Box<dyn Fn([i32; 2], Vec<PathBuf>)>,
}
const SUBCLASS: usize = 0x6c61_7373; // "lass"
impl Drops {
    pub fn accept(hwnd: HWND, on_drop: impl Fn([i32; 2], Vec<PathBuf>) + 'static) -> Result<Self> {
        let boxed: Box<dyn Fn([i32; 2], Vec<PathBuf>)> = Box::new(on_drop);
        let hook = Box::into_raw(Box::new(boxed));
        // SAFETY: our own window on this thread; the hook outlives the subclass (removed in Drop).
        unsafe {
            if !SetWindowSubclass(hwnd, Some(dropped), SUBCLASS, hook as usize).as_bool() {
                drop(Box::from_raw(hook));
                return Err(E_FAIL.into());
            }
            DragAcceptFiles(hwnd, true);
            // An elevated shell still takes drops from Explorer (normal rights).
            for m in [WM_DROPFILES, WM_COPYDATA, 0x0049] {
                let _ = ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, None);
            }
        }
        Ok(Self { hwnd, hook })
    }
}
impl Drop for Drops {
    fn drop(&mut self) {
        // SAFETY: same thread as `accept`; the subclass goes before its hook is freed.
        unsafe {
            DragAcceptFiles(self.hwnd, false);
            let _ = RemoveWindowSubclass(self.hwnd, Some(dropped), SUBCLASS);
            drop(Box::from_raw(self.hook));
        }
    }
}
unsafe extern "system" fn dropped(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if msg != WM_DROPFILES {
        // SAFETY: everything else goes on to the window's own procedure.
        return unsafe { DefSubclassProc(h, msg, w, l) };
    }
    let drop = HDROP(w.0 as _);
    let mut files = vec![];
    let mut at = POINT::default();
    // SAFETY: the system's drop handle, read with bounded buffers and finished once; `data`
    // is the live hook set in `accept`.
    unsafe {
        for i in 0..DragQueryFileW(drop, u32::MAX, None).min(4096) {
            let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
            let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
            files.push(PathBuf::from(String::from_utf16_lossy(&name[..n])));
        }
        let _ = DragQueryPoint(drop, &mut at);
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(h, &mut at);
        DragFinish(drop);
        (*(data as *const Box<dyn Fn([i32; 2], Vec<PathBuf>)>))([at.x, at.y], files);
    }
    LRESULT(0)
}

/// The pointer on screen (physical px on a per-monitor-aware thread).
pub fn cursor() -> [i32; 2] {
    let mut p = POINT::default();
    // SAFETY: writable point.
    let _ = unsafe { GetCursorPos(&mut p) };
    [p.x, p.y]
}
fn overlaps(a: RECT, b: [i32; 4]) -> bool {
    a.right > b[0] && a.left < b[0] + b[2] && a.bottom > b[1] && a.top < b[1] + b[3]
}
unsafe extern "system" fn over_spot(h: HWND, data: LPARAM) -> windows::core::BOOL {
    // SAFETY: `covered` passes its live (spot, hit) pair for this synchronous walk; borrowed
    // handles are only queried.
    unsafe {
        let (spot, hit) = &mut *(data.0 as *mut ([i32; 4], bool));
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let mut class = [0u16; 32];
        let n = GetClassNameW(h, &mut class) as usize;
        let mut cloaked = 0u32;
        let mut r = RECT::default();
        let skip = !IsWindowVisible(h).as_bool()
            || IsIconic(h).as_bool()
            || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())
            || (ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0)
            || (DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                && cloaked != 0)
            || matches!(
                String::from_utf16_lossy(&class[..n]).as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            )
            || {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                pid == std::process::id()
            };
        // The frame without its shadow (V1 DWMWA_EXTENDED_FRAME_BOUNDS).
        let bounds = DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
            || GetWindowRect(h, &mut r).is_ok();
        if !skip && bounds && overlaps(r, *spot) {
            *hit = true;
            return false.into();
        }
    }
    true.into()
}
/// Any app window over the Dock's spot ([x, y, w, h] physical), a maximised one say (V1
/// Dock.Covered with Widgets.AppWindows). Reads no window text: a hung app never stalls it.
pub fn covered(spot: [i32; 4]) -> bool {
    let mut data = (spot, false);
    // SAFETY: the pair outlives the synchronous enumeration.
    let _ = unsafe { EnumWindows(Some(over_spot), LPARAM((&raw mut data) as isize)) };
    data.1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copied_files_rules() {
        let here = std::env::current_dir().expect("cwd");
        let block = hdrop(std::slice::from_ref(&here)).expect("block");
        assert_eq!(&block[..4], 20u32.to_le_bytes(), "the list's offset");
        assert_eq!(&block[16..20], 1u32.to_le_bytes(), "wide");
        let wide: Vec<u8> = from_list(std::slice::from_ref(&here))
            .expect("list")
            .iter()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(&block[20..], wide);
        assert!(hdrop(&[PathBuf::from("relative")]).is_none());
        assert!(
            copy_files(HWND::default(), &[here]).is_err(),
            "never in tests"
        );
    }
    #[test]
    fn trash_list_and_cover_rules() {
        let here = std::env::current_dir().expect("cwd");
        let list = from_list(&[
            here.clone(),
            PathBuf::from("relative"),
            here.join("no-such"),
        ])
        .expect("one path");
        let text = here.as_os_str().encode_wide().count();
        assert_eq!(list.len(), text + 2, "one path, its NUL, the end NUL");
        assert!(list.ends_with(&[0, 0]));
        assert!(from_list(&[PathBuf::from("relative")]).is_none());
        let r = RECT {
            left: 0,
            top: 900,
            right: 1920,
            bottom: 1032,
        };
        assert!(
            overlaps(r, [800, 1000, 300, 80]),
            "maximised window over the Dock"
        );
        assert!(
            !overlaps(r, [800, 1032, 300, 80]),
            "touching its edge isn't covering"
        );
    }
}
