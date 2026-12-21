//! The Windows calls the Games window needs that glass-sys doesn't offer. Live mode only;
//! fixture mode never reaches launch, power or network code. Errors carry no paths or titles.
use crate::art::{self, Bitmap};
use std::{ptr::null_mut, sync::mpsc};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Imaging::*,
        Networking::WinHttp::*,
        Security::Credentials::*,
        System::Com::*,
        UI::{
            Shell::{Common::COMDLG_FILTERSPEC, *},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

/// Hand a game to the shell. A program gets its launch options as separate parameters.
/// `folder`: the working directory (a program's own folder, as Explorer starts it).
pub fn launch(target: &str, args: Option<&str>, folder: Option<&str>) -> bool {
    let params = args.map(HSTRING::from);
    let folder = folder.map(HSTRING::from);
    // SAFETY: strings outlive the synchronous call; no window owner, no verb (default open).
    let r = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            &HSTRING::from(target),
            params
                .as_ref()
                .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            folder
                .as_ref()
                .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}

const TARGET: PCWSTR = w!("GlassV2/SteamGridDB");
/// Where V1 kept the same key (UTF-8 blob, as V2's): read only, never written or removed.
const V1_TARGET: PCWSTR = w!("Glass/steamgriddb_key");
/// The owner's SteamGridDB key, only from Windows Credential Manager: V2's own, else V1's.
pub fn key() -> Option<String> {
    read_key(TARGET).or_else(|| read_key(V1_TARGET))
}
fn read_key(target: PCWSTR) -> Option<String> {
    let mut record = null_mut();
    // SAFETY: constant target, one API-owned record, blob copied then wiped and freed.
    unsafe {
        CredReadW(target, CRED_TYPE_GENERIC, None, &mut record).ok()?;
        let r = &*record;
        let key = if r.CredentialBlob.is_null() || r.CredentialBlobSize == 0 {
            None
        } else {
            let blob =
                std::slice::from_raw_parts_mut(r.CredentialBlob, r.CredentialBlobSize as usize);
            let key = String::from_utf8(blob.to_vec()).ok();
            blob.fill(0);
            key
        };
        CredFree(record.cast());
        key.filter(|k| !k.trim().is_empty())
    }
}
pub fn save_key(key: &str) -> bool {
    let key = key.trim();
    if key.is_empty() || key.len() > 256 || !key.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    let mut blob = key.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(TARGET.0.cast_mut()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(w!("GlassV2").0.cast_mut()),
        ..Default::default()
    };
    // SAFETY: every pointer refers to live, unmodified storage for this synchronous call.
    let ok = unsafe { CredWriteW(&cred, 0).is_ok() };
    blob.fill(0);
    ok
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned WinHTTP handle, closed once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn handle(h: *mut core::ffi::c_void) -> Option<Handle> {
    (!h.is_null()).then_some(Handle(h))
}
/// HTTPS GET to SteamGridDB only. `bearer` goes in a header, never in the URL or a log.
pub fn get(url: &str, bearer: Option<&str>, limit: usize) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    if !matches!(host, "www.steamgriddb.com" | "cdn2.steamgriddb.com") || url.contains(['\r', '\n'])
    {
        return None;
    }
    let path = format!("/{path}");
    let begun = std::time::Instant::now();
    let header = bearer.map(|k| HSTRING::from(format!("Authorization: Bearer {k}")));
    // SAFETY: strings stay alive through synchronous calls; handles drop in reverse order;
    // reads are bounded by the buffer and `limit`.
    unsafe {
        let session = handle(WinHttpOpen(
            w!("GlassV2 Games"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 10000, 10000).ok()?;
        let connection = handle(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = handle(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        // No cookies and no redirects: every byte comes from the allowlisted host asked.
        let flags = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&flags.to_ne_bytes()),
        )
        .ok()?;
        let h = header.as_ref().map(|h| &h[..]);
        WinHttpSendRequest(request.0, h, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, null_mut()).ok()?;
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut out = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            // One overall deadline: a server trickling bytes can't hold the worker.
            if begun.elapsed() > std::time::Duration::from_secs(30) {
                return None;
            }
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n).ok()?;
            if n == 0 {
                return Some(out);
            }
            if out.len() + n as usize > limit {
                return None;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
}

/// Decode a cover file to a portrait bitmap: centre-cropped to 2:3, scaled, corners rounded.
/// Call on a thread with COM initialised.
pub fn decode(path: &std::path::Path, width: u32, height: u32, radius: f32) -> Option<Bitmap> {
    // SAFETY: WIC objects are local; CopyPixels writes exactly width*height*4 bytes.
    unsafe {
        let f: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let d = f
            .CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = d.GetFrame(0).ok()?;
        let (mut sw, mut sh) = (0, 0);
        frame.GetSize(&mut sw, &mut sh).ok()?;
        if sw == 0 || sh == 0 || sw > 8192 || sh > 8192 {
            return None;
        }
        // Crop the source to the target aspect before scaling.
        let (cw, ch) = if sw as u64 * height as u64 > sh as u64 * width as u64 {
            ((sh as u64 * width as u64 / height as u64) as u32, sh)
        } else {
            (sw, (sw as u64 * height as u64 / width as u64) as u32)
        };
        let clip = f.CreateBitmapClipper().ok()?;
        let r = WICRect {
            X: ((sw - cw) / 2) as i32,
            Y: ((sh - ch) / 2) as i32,
            Width: cw as i32,
            Height: ch as i32,
        };
        clip.Initialize(&frame, &r).ok()?;
        let scaler = f.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(
                &clip,
                width,
                height,
                WICBitmapInterpolationModeHighQualityCubic,
            )
            .ok()?;
        let src = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &scaler).ok()?;
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        src.CopyPixels(std::ptr::null(), width * 4, &mut bgra)
            .ok()?;
        let mut b = Bitmap {
            width,
            height,
            bgra: bgra.into(),
        };
        art::round(&mut b, radius);
        Some(b)
    }
}

/// A file or folder picker on its own STA thread; the UI keeps running.
pub fn pick(folder: bool) -> mpsc::Receiver<Option<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // SAFETY: this thread owns the STA and every dialog interface; the shell's path
        // string is copied before its task memory is freed.
        let path = unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                None
            } else {
                let r = (|| {
                    let dialog: IFileOpenDialog =
                        CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                    let mut options = dialog.GetOptions().ok()?
                        | FOS_FORCEFILESYSTEM
                        | FOS_NOCHANGEDIR
                        | FOS_DONTADDTORECENT;
                    if folder {
                        options |= FOS_PICKFOLDERS;
                        dialog.SetTitle(w!("Choose a game folder")).ok()?;
                    } else {
                        options |= FOS_FILEMUSTEXIST;
                        dialog.SetTitle(w!("Choose a game")).ok()?;
                        let filters = [
                            COMDLG_FILTERSPEC {
                                pszName: w!("Games and shortcuts"),
                                pszSpec: w!("*.exe;*.lnk;*.url"),
                            },
                            COMDLG_FILTERSPEC {
                                pszName: w!("All files"),
                                pszSpec: w!("*.*"),
                            },
                        ];
                        dialog.SetFileTypes(&filters).ok()?;
                    }
                    dialog.SetOptions(options).ok()?;
                    dialog.Show(None).ok()?;
                    let item = dialog.GetResult().ok()?;
                    let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                    let s = name.to_string().ok();
                    CoTaskMemFree(Some(name.0.cast()));
                    s
                })();
                CoUninitialize();
                r
            }
        };
        let _ = tx.send(path);
    });
    rx
}

/// Image paths of running processes (query-only access). Never logged.
pub fn processes() -> Vec<String> {
    use windows::Win32::System::{Diagnostics::ToolHelp::*, Threading::*};
    let mut out = vec![];
    // SAFETY: an owned snapshot, entries sized before use, each process handle closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                let mut name = [0u16; 1024];
                let mut len = name.len() as u32;
                if QueryFullProcessImageNameW(
                    p,
                    PROCESS_NAME_WIN32,
                    PWSTR(name.as_mut_ptr()),
                    &mut len,
                )
                .is_ok()
                {
                    out.push(String::from_utf16_lossy(&name[..len as usize]));
                }
                let _ = CloseHandle(p);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}
/// The front window is this process's own (or none is), so losing focus to it is no "click outside".
pub fn foreground_is_ours() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut pid = 0;
    // SAFETY: a borrowed foreground handle; the id goes to a local.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == 0 || pid == std::process::id()
}
/// WM_CLOSE (Alt+F4, the Dock's Quit and Close window) only asks to close, so the window
/// leaves with its close motion. glass-ui's host hides on WM_CLOSE at once, with no motion.
static CLOSE_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn ask_on_close(hwnd: HWND) {
    // SAFETY: our own window on this thread; the subclass lives as long as the window.
    let _ = unsafe { SetWindowSubclass(hwnd, Some(on_close), 1, 0) };
}
unsafe extern "system" fn on_close(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE, WM_NULL};
    if msg == WM_CLOSE {
        CLOSE_ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: a no-op message to our own window wakes the pump's idle wait.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
        return LRESULT(0);
    }
    // SAFETY: every other message goes on to glass-ui's window procedure.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}
/// True once after a WM_CLOSE.
pub fn close_asked() -> bool {
    CLOSE_ASKED.swap(false, std::sync::atomic::Ordering::Relaxed)
}
/// Program of the foreground window, for learn-from-play.
pub fn foreground_program() -> Option<String> {
    use windows::Win32::{System::Threading::*, UI::WindowsAndMessaging::*};
    // SAFETY: borrowed foreground handle; query-only process handle closed before return.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut name = [0u16; 1024];
        let mut len = name.len() as u32;
        let ok =
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len)
                .is_ok();
        let _ = CloseHandle(p);
        ok.then(|| String::from_utf16_lossy(&name[..len as usize]))
    }
}
/// V1's built-in places for loose games: itch's apps, Downloads, Desktop, Documents\Games and
/// every fixed drive's \Games.
pub fn game_roots() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    use windows::Win32::UI::Shell::*;
    let known = |id: &windows_core::GUID| {
        // SAFETY: the returned string is copied and then freed with CoTaskMemFree.
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let out = p.to_string().ok().map(PathBuf::from);
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            out
        }
    };
    let mut v = vec![];
    v.extend(known(&FOLDERID_RoamingAppData).map(|p| p.join(r"itch\apps")));
    v.extend(known(&FOLDERID_Downloads));
    v.extend(known(&FOLDERID_Desktop));
    v.extend(known(&FOLDERID_Documents).map(|p| p.join("Games")));
    v.extend(fixed_drives().into_iter().map(|d| d.join("Games")));
    v
}
/// Every fixed drive's root (`C:\`, `D:\`, ...).
pub fn fixed_drives() -> Vec<std::path::PathBuf> {
    use windows::Win32::Storage::FileSystem::*;
    // SAFETY: plain bit mask of present drive letters.
    let drives = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| drives & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|root| {
            let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
            // SAFETY: NUL-terminated root path. 3 = DRIVE_FIXED.
            unsafe { GetDriveTypeW(windows_core::PCWSTR(wide.as_ptr())) == 3 }
        })
        .map(std::path::PathBuf::from)
        .collect()
}
/// The package family Windows derives from an Xbox game's identity, only when that package is
/// installed for this user (a leftover `XboxGames` folder is not a game that starts).
pub fn xbox_family(name: &str, publisher: &str) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::*;
    let mut name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut publisher: Vec<u16> = publisher.encode_utf16().chain([0]).collect();
    let id = PACKAGE_ID {
        name: PWSTR(name.as_mut_ptr()),
        publisher: PWSTR(publisher.as_mut_ptr()),
        ..Default::default()
    };
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let (mut count, mut size) = (0u32, 0u32);
    // SAFETY: NUL-terminated name and publisher live across the call; bounded output buffer.
    // The second call only asks for the count (no buffers): it fails with "insufficient
    // buffer" when packages exist, and returns success with 0 when none are installed.
    unsafe {
        if PackageFamilyNameFromId(&id, &mut len, Some(PWSTR(buf.as_mut_ptr()))) != ERROR_SUCCESS {
            return None;
        }
        let family = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]);
        let _ =
            GetPackagesByPackageFamily(&HSTRING::from(&family), &mut count, None, &mut size, None);
        (count > 0).then_some(family)
    }
}
/// A program's ProductName from its version resource, in its first listed language.
pub fn product_name(exe: &std::path::Path) -> Option<String> {
    use windows::Win32::Storage::FileSystem::*;
    let wide: Vec<u16> = exe
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect();
    let path = windows_core::PCWSTR(wide.as_ptr());
    // SAFETY: NUL-terminated path; the buffer is sized by the first call and outlives every
    // pointer VerQueryValueW returns into it; lengths are checked before reading.
    unsafe {
        let size = GetFileVersionInfoSizeW(path, None);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(path, None, size, buf.as_mut_ptr().cast()).ok()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        let query = |q: &str, p: &mut *mut std::ffi::c_void, len: &mut u32| {
            let q: Vec<u16> = q.encode_utf16().chain([0]).collect();
            VerQueryValueW(
                buf.as_ptr().cast(),
                windows_core::PCWSTR(q.as_ptr()),
                p,
                len,
            )
            .as_bool()
        };
        if !query(r"\VarFileInfo\Translation", &mut p, &mut len) || len < 4 {
            return None;
        }
        let lang = *(p as *const u16);
        let page = *(p as *const u16).add(1);
        if !query(
            &format!(r"\StringFileInfo\{lang:04x}{page:04x}\ProductName"),
            &mut p,
            &mut len,
        ) || len == 0
        {
            return None;
        }
        let text = std::slice::from_raw_parts(p as *const u16, len as usize);
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        Some(String::from_utf16_lossy(&text[..end]))
    }
}
pub fn steam_root() -> Option<String> {
    use windows::Win32::System::Registry::*;
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: bounded output buffer and size; string value type requested.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam"),
            w!("SteamPath"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let n = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n]).replace('/', "\\"))
}
/// The active ModePicker / G-Helper slot.
pub fn mode() -> Option<u8> {
    glass_sys::panel_data::plans()
        .ok()?
        .into_iter()
        .find(|p| p.active)
        .map(|p| p.id)
}
pub fn plans() -> Vec<(u8, String)> {
    glass_sys::panel_data::plans()
        .map(|v| v.into_iter().map(|p| (p.id, p.name)).collect())
        .unwrap_or_default()
}
/// Switch through ModePicker V2's `--mode` (glass-sys's one mode path, V1 only as the last
/// fallback). Refused while a game is in front.
pub fn set_mode(id: u8) -> bool {
    if glass_sys::desktop::Fullscreen::default()
        .active(&[])
        .unwrap_or(true)
    {
        return false;
    }
    glass_sys::controls::set_power_mode(id)
}
