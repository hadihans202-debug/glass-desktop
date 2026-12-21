//! An app's or file's actions for Spotlight and Apps (V1 AppMenu): run as administrator,
//! Properties, Desktop shortcut, a Store app's settings page and copying a path.
use crate::catalog::{App, Launch};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile},
        UI::{
            Shell::{
                FOLDERID_Desktop, ILFree, IShellLinkW, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
                SHOP_FILEPATH, SHObjectProperties, SHParseDisplayName, ShellExecuteW, ShellLink,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

fn execute(verb: PCWSTR, target: &str, dir: Option<&Path>) -> bool {
    if target.is_empty() || target.contains('\0') {
        return false;
    }
    let dir = dir.map(HSTRING::from);
    // SAFETY: terminated verb, target and folder live through the call. No command line.
    unsafe {
        ShellExecuteW(
            None,
            verb,
            &HSTRING::from(target),
            None,
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            SW_SHOWNORMAL,
        )
        .0 as usize
            > 32
    }
}

/// Ask the registered Windows app for its own canonical runas command. No
/// guessed executable or parsed command line. Called on demand in the client.
pub fn registered_admin(id: &str, invoke: bool) -> bool {
    use windows::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::{
            Shell::{
                BHID_SFUIObject, CMF_NORMAL, CMINVOKECOMMANDINFO, GCS_VERBW, IContextMenu,
                IShellItem, SHCreateItemFromParsingName,
            },
            WindowsAndMessaging::{CreatePopupMenu, DestroyMenu},
        },
    };
    use windows::core::{PCSTR, PSTR};
    if id.is_empty()
        || id.len() > 512
        || id.contains(['\\', '/', ':', '\0'])
        || matches!(id, "." | "..")
    {
        return false;
    }
    // SAFETY: balance this apartment on this thread after releasing the menu
    // and item. The only command considered is the exact Windows verb runas.
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return false;
        }
        let result = (|| -> windows::core::Result<bool> {
            let name = HSTRING::from(format!(r"shell:AppsFolder\{id}"));
            let item: IShellItem = SHCreateItemFromParsingName(&name, None)?;
            let menu: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
            let h = CreatePopupMenu()?;
            let query = menu.QueryContextMenu(h, 0, 1, 0x7fff, CMF_NORMAL);
            let mut ok = false;
            if query.is_ok() {
                for offset in 0..(query.0 as usize & 0xffff).min(512) {
                    let mut verb = [0u16; 128];
                    if menu
                        .GetCommandString(
                            offset,
                            GCS_VERBW,
                            None,
                            PSTR(verb.as_mut_ptr().cast()),
                            verb.len() as u32,
                        )
                        .is_ok()
                        && verb[..6] == [114, 117, 110, 97, 115, 0]
                    {
                        ok = !invoke
                            || menu
                                .InvokeCommand(&CMINVOKECOMMANDINFO {
                                    cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                                    lpVerb: PCSTR(offset as *const u8),
                                    nShow: SW_SHOWNORMAL.0,
                                    ..Default::default()
                                })
                                .is_ok();
                        break;
                    }
                }
            }
            let _ = DestroyMenu(h);
            Ok(ok)
        })();
        CoUninitialize();
        result.unwrap_or(false)
    }
}
#[test]
fn registered_ids_are_not_paths() {
    for id in ["", "..", r"C:\app.exe", r"foo\bar", "a/b", "shell:Other"] {
        assert!(!registered_admin(id, false));
    }
}

/// A fixed message never includes the catalog target, a path or arguments.
/// One client for fixed maintenance operations. The receiving ModePicker also
/// validates the operation and uses the existing sign-in helper first.
pub fn maintenance(job: &str) -> Option<i32> {
    use std::os::windows::process::CommandExt;
    if !matches!(
        job,
        "admin_probe"
            | "admin_audio"
            | "admin_temp"
            | "admin_dns"
            | "admin_renew"
            | "admin_winsock"
            | "glass-start-on"
            | "glass-start-off"
    ) {
        return None;
    }
    std::process::Command::new(
        std::env::current_exe()
            .ok()?
            .with_file_name("ModePickerV2.exe"),
    )
    .args(["--glass-maintenance", job])
    .creation_flags(0x0800_0000)
    .status()
    .ok()?
    .code()
}
#[test]
fn maintenance_rejects_arbitrary_arguments() {
    for invalid in ["", "admin_dns extra", "--do", "glass-start-on other"] {
        assert_eq!(maintenance(invalid), None);
    }
}

pub fn admin_notice(failed: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MessageBoxW};
    let body = if failed {
        w!("The administrator launch was cancelled or could not be completed.")
    } else {
        w!("Windows did not provide a usable program file or matching shortcut for this app.")
    };
    // SAFETY: both strings are static, terminated UTF-16.
    unsafe {
        MessageBoxW(
            None,
            body,
            w!("Glass · Run as administrator"),
            MB_ICONINFORMATION,
        );
    }
}

/// Through ModePicker V2 (installed beside Glass): its admin helper starts an always-admin app
/// with no prompt, anything else gets Windows' own UAC prompt for that app. Without ModePicker,
/// Windows' prompt directly.
pub fn run_as_admin(target: &std::path::Path) -> bool {
    if !target.exists() {
        return false;
    }
    let helper = std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("ModePickerV2.exe"))
        .filter(|p| p.is_file());
    match helper {
        // This transfers the request only. The client survives Spotlight closing,
        // handles UAC and reports failure. Never record this as a successful launch.
        Some(mp) => std::process::Command::new(mp)
            .arg("--glass-admin")
            .arg(target)
            .spawn()
            .is_ok(),
        None => run_as(target),
    }
}
/// Windows' own "Run as administrator": the UAC prompt names the app.
pub fn run_as(path: &Path) -> bool {
    path.is_absolute()
        && path.exists()
        && path
            .to_str()
            .is_some_and(|p| execute(w!("runas"), p, path.parent()))
}

/// Explorer's Properties sheet for a file.
pub fn properties(path: &Path) -> bool {
    // SAFETY: the terminated path lives through the call; the shell shows its own sheet.
    path.exists()
        && unsafe {
            SHObjectProperties(None, SHOP_FILEPATH, &HSTRING::from(path), PCWSTR::null()).as_bool()
        }
}

/// The text on the clipboard (Copy path).
pub fn copy_text(text: &str) -> bool {
    crate::wifi::copy(text).is_ok()
}

/// A Store app's family name from its id (`Family!App`), only if it is a plain name.
fn family(app: &App) -> Option<&str> {
    match &app.launch {
        Launch::AppId(id) => family_of(id),
        _ => None,
    }
}
fn family_of(id: &str) -> Option<&str> {
    let (family, _) = id.split_once('!')?;
    (!family.is_empty()
        && family
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
    .then_some(family)
}
/// Settings' page for a Store app (reset, repair, background permission), V1 "App settings".
pub fn has_settings(app: &App) -> bool {
    family(app).is_some()
}
pub fn app_settings(app: &App) -> bool {
    family(app).is_some_and(|f| {
        execute(
            w!("open"),
            &format!("ms-settings:appsfeatures-app?{f}"),
            None,
        )
    })
}

/// A file name Windows accepts, from an app's display name.
fn file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c))
        .collect();
    let clean = clean.trim().trim_end_matches('.').trim();
    if clean.is_empty() {
        "App".into()
    } else {
        clean.chars().take(80).collect()
    }
}
fn desktop() -> Option<PathBuf> {
    // SAFETY: the returned string is owned by us and freed once.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}
/// A Desktop shortcut that starts the app the way Start does (V1 DesktopShortcut): its own
/// shortcut copied, or a new one to the Start entry. One of that name already there is kept.
/// Runs on a COM thread (the screens' STA).
pub fn desktop_shortcut(app: &App) -> bool {
    let Some(dir) = desktop() else {
        return false;
    };
    let out = dir.join(format!("{}.lnk", file_name(&app.name)));
    if out.exists() {
        return true;
    }
    match &app.launch {
        Launch::File(p) if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) => {
            std::fs::copy(p, &out).is_ok()
        }
        Launch::File(p) if p.is_absolute() && p.is_file() => write_link(&out, |link| {
            // SAFETY: terminated strings live through each call on this link.
            unsafe {
                link.SetPath(&HSTRING::from(p.as_path()))?;
                if let Some(d) = p.parent() {
                    link.SetWorkingDirectory(&HSTRING::from(d))?;
                }
            }
            Ok(())
        }),
        Launch::AppId(id) if !id.contains(['\\', '/', ':', '\0', '"']) => {
            write_link(&out, |link| {
                // SAFETY: the parsed PIDL is copied by SetIDList and freed once here.
                unsafe {
                    let mut pidl = std::ptr::null_mut();
                    SHParseDisplayName(
                        &HSTRING::from(format!("shell:AppsFolder\\{id}")),
                        None,
                        &mut pidl,
                        0,
                        None,
                    )?;
                    let r = link.SetIDList(pidl);
                    ILFree(Some(pidl));
                    r
                }
            })
        }
        _ => false,
    }
}
fn write_link(out: &Path, set: impl FnOnce(&IShellLinkW) -> windows::core::Result<()>) -> bool {
    // SAFETY: a local ShellLink object on this COM thread, saved once to a terminated path.
    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
        else {
            return false;
        };
        set(&link).is_ok()
            && link
                .cast::<IPersistFile>()
                .and_then(|f| f.Save(&HSTRING::from(out), true))
                .is_ok()
    }
}

#[test]
fn names_and_families() {
    assert_eq!(file_name("Visual Studio: Code?"), "Visual Studio Code");
    assert_eq!(file_name(" ..  "), "App");
    assert_eq!(file_name("a/b\\c."), "abc");
    assert_eq!(
        family_of("Microsoft.Calc_8wekyb3d8bbwe!App"),
        Some("Microsoft.Calc_8wekyb3d8bbwe")
    );
    assert_eq!(family_of("Chrome"), None);
    assert_eq!(family_of("a&b!App"), None);
    let idx = crate::catalog::Index::fixture();
    assert!(
        idx.apps().iter().all(|a| !has_settings(a)),
        "fixtures run nothing"
    );
}
