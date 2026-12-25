use super::*;
use crate::pilot_data::{self, Image};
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
pub(super) fn data(file: &Path) -> Result<IDataObject> {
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
/// A file's own icon at the size it was drawn in (its 256 px picture, else its 48 px one), so the
/// shell never scales it: its scaling leaves steps on every curve.
pub fn icon(file: &str) -> Option<Image> {
    if !Path::new(file).is_absolute() {
        return None;
    }
    // SAFETY: the path stays valid throughout this synchronous call.
    let item: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(&HSTRING::from(file), None) }.ok()?;
    largest(|px| pilot_data::catalog_icon(item.clone(), px).ok())
}
/// The same for a Start entry (its app id).
pub fn app_icon(id: &str) -> Option<Image> {
    largest(|px| pilot_data::sized_icon(id, px).ok())
}
fn largest(read: impl Fn(i32) -> Option<Image>) -> Option<Image> {
    read(256)
        .filter(|i| !framed(i))
        .or_else(|| read(48).filter(|i| !framed(i)))
}
/// Asked for more pixels than an icon has, the shell centres the 48 px one in a thin grey square:
/// a line along the outer edge with nothing just inside it.
pub(crate) fn framed(i: &Image) -> bool {
    let (w, h) = (i.width, i.height);
    let seen = |x: u32, y: u32| i.pixels[((y * w + x) * 4 + 3) as usize] > 0;
    let d = w.min(h) / 16;
    d > 0
        && (d..w - d).all(|x| seen(x, 0) && !seen(x, d) && !seen(x, h - 1 - d))
        && (d..h - d).all(|y| seen(0, y) && !seen(d, y) && !seen(w - 1 - d, y))
}
#[test]
fn a_small_icon_in_the_shells_square_is_told_from_a_full_one() {
    let image = |alpha: fn(u32, u32) -> u8| Image {
        width: 96,
        height: 96,
        pixels: (0..96 * 96)
            .flat_map(|i| [0, 0, 0, alpha(i % 96, i / 96)])
            .collect(),
    };
    let line = image(|x, y| match x.min(y).min(95 - x).min(95 - y) {
        0 => 48,
        1 => 36,
        24.. => 255,
        _ => 0,
    });
    assert!(framed(&line));
    assert!(!framed(&image(|_, _| 255)), "a full tile");
    assert!(!framed(&image(|x, y| if x.min(y) > 24 { 255 } else { 0 })));
    // The big picture is dropped for the small one it holds, never shown in its square.
    let got = largest(|px| {
        Some(if px == 256 {
            line.clone()
        } else {
            image(|_, _| 255)
        })
    });
    assert!(got.is_some_and(|i| !framed(&i)));
}
/// The name Start shows: a packaged app's shell name, or an exe's file description.
pub fn display_name(id: &Identity) -> Option<String> {
    use crate::app_names::{bare_family, of_app, of_exe, own_exe};
    match id {
        Identity::Exe(path) if own_exe(path) => of_exe(path),
        Identity::Exe(path) => shell_display(id).or_else(|| of_exe(path)),
        // An echo of the raw id is not a name.
        Identity::App(aumid) => shell_display(id)
            .filter(|n| !n.eq_ignore_ascii_case(aumid) && !bare_family(n))
            .or_else(|| of_app(aumid)),
    }
}
fn shell_display(id: &Identity) -> Option<String> {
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
/// A new picture's place, still clear. In one update: shown first and cleared after, it stood
/// on the screen for a frame without its card.
fn clear_at(rect: RECT) -> DWM_THUMBNAIL_PROPERTIES {
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
        rcDestination: rect,
        opacity: 0,
        fVisible: true.into(),
        ..Default::default()
    }
}
#[test]
fn a_new_picture_is_clear_from_its_first_frame() {
    let p = clear_at(RECT::default());
    // (the struct is packed: copies, not references)
    let (flags, opacity) = (p.dwFlags, p.opacity);
    assert!(flags & DWM_TNP_OPACITY != 0 && opacity == 0);
}
/// A live picture of `app`, clear until `Thumbnail::set_opacity` brings it in.
pub fn live(destination: isize, app: &AppWindow, place: [i32; 4]) -> Result<Thumbnail> {
    let owner = HWND(destination as _);
    let [left, top, w, h] = place;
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
    let rect = RECT {
        left: left + dx,
        top: top + dy,
        right: left + w - dx,
        bottom: top + h - dy,
    };
    if owner == source || !area(rect) {
        return Err(E_INVALIDARG.into());
    }
    // SAFETY: DWM validates both handles and copies the properties; the registration is owned
    // before the update, so a refused one is dropped.
    unsafe {
        let thumb = Thumbnail(DwmRegisterThumbnail(owner, source)?, rect);
        DwmUpdateThumbnailProperties(thumb.0, &clear_at(rect))?;
        Ok(thumb)
    }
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
