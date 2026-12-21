use super::*;
use std::path::{Path, PathBuf};
use windows::{
    Win32::System::{Com::*, Ole::*},
    core::HSTRING,
};

pub fn downloads() -> Result<PathBuf> {
    // SAFETY: the shell returns a terminated string allocated by COM.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None)?;
        let path = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        Ok(PathBuf::from(path?))
    }
}
fn data(file: &Path) -> Result<IDataObject> {
    if !file.is_absolute() {
        return Err(E_INVALIDARG.into());
    }
    // SAFETY: request the shell's own data object for a selected item.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file), None)?;
        item.BindToHandler(None, &BHID_DataObject)
    }
}
pub fn drag(owner: HWND, file: &Path) -> Result<()> {
    // SAFETY: scope OLE to this UI call and offer copy only. No file changes here.
    unsafe {
        OleInitialize(None)?;
        let result =
            data(file).and_then(|object| SHDoDragDrop(Some(owner), &object, None, DROPEFFECT_COPY));
        OleUninitialize();
        result?;
    }
    Ok(())
}
pub fn open_file(file: &Path) -> Result<()> {
    if !file.is_absolute() || !file.exists() {
        return Err(E_INVALIDARG.into());
    }
    // SAFETY: user-selected absolute shell item. No arguments or elevation verb.
    unsafe {
        let r = ShellExecuteW(
            None,
            windows::core::w!("open"),
            &HSTRING::from(file),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if r.0 as usize <= 32 {
            return Err(E_FAIL.into());
        }
    }
    Ok(())
}
/// The name Start shows: a packaged app's shell name, or an exe's file description.
pub fn display_name(id: &Identity) -> Option<String> {
    use windows::Win32::UI::Shell::{
        IShellItem2, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY,
    };
    let (path, key) = match id {
        Identity::App(aumid) => (format!("shell:AppsFolder\\{aumid}"), None),
        // PKEY_FileDescription.
        Identity::Exe(path) => (
            path.clone(),
            Some(PROPERTYKEY {
                fmtid: GUID::from_u128(0x0cef7d53_fa64_11d1_a203_0000f81fedee),
                pid: 3,
            }),
        ),
    };
    // SAFETY: called on the dock worker's COM apartment; the task-allocated string is freed here.
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let text = match key {
            Some(k) => item.GetString(&k).ok()?,
            None => item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?,
        };
        if text.is_null() {
            return None;
        }
        let name = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        name.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    }
}
pub fn live(destination: isize, app: &AppWindow, area: [i32; 4]) -> Result<Thumbnail> {
    let owner = HWND(destination as _);
    let [left, top, w, h] = area;
    if !matches_pid(owner, std::process::id()) || app.tucked || w <= 0 || h <= 0 {
        return Err(E_INVALIDARG.into());
    }
    let source = app.checked()?;
    let bounds = source_bounds(source)?;
    let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    if width <= 0 || height <= 0 {
        return Err(E_INVALIDARG.into());
    }
    let scale = (w as f32 / width as f32).min(h as f32 / height as f32);
    let (dx, dy) = (
        (w - (width as f32 * scale) as i32) / 2,
        (h - (height as f32 * scale) as i32) / 2,
    );
    Thumbnail::new(
        owner,
        source,
        RECT {
            left: left + dx,
            top: top + dy,
            right: left + w - dx,
            bottom: top + h - dy,
        },
    )
}
#[test]
fn shell_copy_source() -> Result<()> {
    // SAFETY: this isolated thread owns its apartment. No destination or drop.
    unsafe {
        OleInitialize(None)?;
        let item = data(&std::env::current_exe().map_err(|_| E_FAIL)?)?;
        let format = FORMATETC {
            cfFormat: 15,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let result = item.QueryGetData(&format);
        drop(item);
        OleUninitialize();
        result.ok()
    }
}
