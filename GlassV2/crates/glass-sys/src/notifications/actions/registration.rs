//! Resolve an app's registered toast handler on a COM worker, never from toast XML.
use std::{
    collections::HashMap,
    io::Read,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
    sync::Mutex,
    time::{Duration, Instant},
};
use windows::{
    ApplicationModel::AppInfo,
    Data::Xml::Dom::XmlElement,
    Win32::{
        Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
        System::{
            Com::{StructuredStorage::*, *},
            Registry::*,
        },
        UI::Shell::{PropertiesSystem::IPropertyStore, *},
    },
    core::{GUID, HSTRING, Interface, h, w},
};

fn valid_id(app: &str) -> bool {
    !app.trim().is_empty()
        && app.encode_utf16().count() <= 128
        && !app.contains(['\\', '/'])
        && !app.chars().any(char::is_control)
}
fn guid(s: &str) -> Option<GUID> {
    let s = s.trim();
    let raw = s
        .strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
        .unwrap_or(s);
    GUID::try_from(raw).ok().filter(|v| *v != GUID::zeroed())
}
pub(super) fn registered(app: &str) -> Option<GUID> {
    if !valid_id(app) {
        return None;
    }
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{app}"));
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = [0u16; 64];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        // SAFETY: REG_SZ only, buffer size in bytes. Never interpret a ProgID as a GUID.
        let status = unsafe {
            RegGetValueW(
                root,
                &key,
                w!("CustomActivator"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status.is_ok() {
            let n = buf.iter().position(|v| *v == 0)?;
            return guid(&String::from_utf16(&buf[..n]).ok()?);
        }
    }
    if let Some((family, id)) = app.split_once('!') {
        if family.is_empty() || id.is_empty() || id.contains('!') {
            return None;
        }
        let info = AppInfo::GetFromAppUserModelId(&HSTRING::from(app)).ok()?;
        if !info
            .AppUserModelId()
            .ok()?
            .to_string_lossy()
            .eq_ignore_ascii_case(app)
            || !info
                .PackageFamilyName()
                .ok()?
                .to_string_lossy()
                .eq_ignore_ascii_case(family)
        {
            return None;
        }
        let path = PathBuf::from(info.Package().ok()?.InstalledPath().ok()?.to_os_string());
        if !local(&path) {
            return None;
        }
        let file = path.join("AppxManifest.xml");
        let mut xml = String::new();
        const MAX: u64 = 2 * 1024 * 1024;
        std::fs::File::open(file)
            .ok()?
            .take(MAX + 1)
            .read_to_string(&mut xml)
            .ok()?;
        if xml.len() as u64 > MAX {
            return None;
        }
        return manifest(&xml, id);
    }
    shortcut(app)
}

fn manifest(xml: &str, id: &str) -> Option<GUID> {
    let doc = super::document(xml).ok()?;
    // No ID interpolation in XPath, and never borrow a sibling application's activation.
    let apps=doc.SelectNodes(h!("/*[local-name()='Package']/*[local-name()='Applications']/*[local-name()='Application']")).ok()?;
    for i in 0..apps.Length().ok()? {
        let app = apps.Item(i).ok()?.cast::<XmlElement>().ok()?;
        if app
            .GetAttribute(h!("Id"))
            .ok()?
            .to_string_lossy()
            .eq_ignore_ascii_case(id)
        {
            let node=app.SelectSingleNode(h!("./*[local-name()='Extensions']/*[local-name()='Extension' and @Category='windows.toastNotificationActivation']/*[local-name()='ToastNotificationActivation']")).ok()?.cast::<XmlElement>().ok()?;
            return guid(
                &node
                    .GetAttribute(h!("ToastActivatorCLSID"))
                    .ok()?
                    .to_string_lossy(),
            );
        }
    }
    None
}

fn local(p: &Path) -> bool {
    p.is_absolute()
        && matches!(p.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(),Prefix::Disk(_)))
}
fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: use the OS Start roots only, and release the shell string before returning.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        let path = PathBuf::from(path.ok()?);
        local(&path).then_some(path)
    }
}
fn properties(path: &Path) -> Option<(String, GUID)> {
    let key = |pid| windows::Win32::Foundation::PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid,
    };
    // SAFETY: load only the local shortcut's own metadata. Never resolve or run its target.
    // Each successfully acquired PROPVARIANT is cleared before any early return.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(path.as_os_str()), STGM_READ)
            .ok()?;
        let store = link.cast::<IPropertyStore>().ok()?;
        let mut cls = store.GetValue(&key(26)).ok()?;
        let g = PropVariantToGUID(&cls);
        let _ = PropVariantClear(&mut cls);
        let g = g.ok().filter(|v| *v != GUID::zeroed())?;
        let mut value = store.GetValue(&key(5)).ok()?;
        let mut chars = [0u16; 129];
        let result = PropVariantToString(&value, &mut chars);
        let _ = PropVariantClear(&mut value);
        result.ok()?;
        let n = chars.iter().position(|v| *v == 0)?;
        let id = String::from_utf16(&chars[..n]).ok()?;
        valid_id(&id).then_some((id, g))
    }
}
fn plain(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
}
#[derive(Default)]
struct Index {
    built: Option<Instant>,
    links: HashMap<String, PathBuf>,
}
impl Index {
    fn scan(&mut self) {
        self.links.clear();
        let mut left = 4096usize;
        for root in [&FOLDERID_Programs, &FOLDERID_CommonPrograms]
            .into_iter()
            .filter_map(known_folder)
        {
            let mut dirs = vec![root];
            while let Some(dir) = dirs.pop() {
                if !plain(&dir) {
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    if left == 0 {
                        break;
                    }
                    left -= 1;
                    let path = entry.path();
                    if !plain(&path) {
                        continue;
                    }
                    if path.is_dir() {
                        dirs.push(path);
                    } else if path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                        && let Some((id, _)) = properties(&path)
                    {
                        self.links.entry(id.to_ascii_lowercase()).or_insert(path);
                    }
                }
                if left == 0 {
                    break;
                }
            }
        }
        self.built = Some(Instant::now());
    }
}
fn shortcut(app: &str) -> Option<GUID> {
    static INDEX: std::sync::LazyLock<Mutex<Index>> = std::sync::LazyLock::new(Default::default);
    let path = {
        let mut index = INDEX.lock().ok()?;
        if index
            .built
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(600))
        {
            index.scan();
        }
        index.links.get(&app.to_ascii_lowercase())?.clone()
    };
    // The cache is a location hint only. A removed or replaced shortcut cannot
    // authorize the previous handler.
    if !plain(&path) {
        return None;
    }
    let (id, g) = properties(&path)?;
    id.eq_ignore_ascii_case(app).then_some(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_validates_exact_ids_and_nonzero_guids() {
        for id in ["", "  ", "x\0y", r"one\two", "one/two"] {
            assert!(!valid_id(id));
        }
        assert!(valid_id("Example_abc!Main"));
        assert!(guid("{00000000-0000-0000-0000-000000000000}").is_none());
        assert!(guid("example.server").is_none());
        assert!(!local(Path::new(r"\\server\share\file.lnk")));
        assert!(local(Path::new(r"C:\Local\program.lnk")));
    }
    #[test]
    fn registration_scopes_to_the_requested_store_application() -> windows::core::Result<()> {
        let _worker = crate::status::Worker::new()?;
        let xml = r#"<Package xmlns="urn:sample" xmlns:d="urn:desktop"><Applications>
          <Application Id="Main"/>
          <Application Id="Main.Second"><Extensions>
            <d:Extension Category="windows.toastNotificationActivation">
              <d:ToastNotificationActivation ToastActivatorCLSID="{10000000-0000-0000-0000-000000000001}"/>
            </d:Extension>
          </Extensions></Application>
        </Applications></Package>"#;
        assert_eq!(
            manifest(xml, "Main.Second"),
            Some(GUID::from_u128(0x10000000_0000_0000_0000_000000000001))
        );
        assert!(manifest(xml, "Main").is_none());
        assert!(manifest(xml, "main' or 1=1").is_none());
        assert!(
            manifest(
                &xml.replace("windows.toastNotificationActivation", "other"),
                "Main.Second"
            )
            .is_none()
        );
        assert!(manifest(&format!("<!DOCTYPE Package>{xml}"), "Main.Second").is_none());
        Ok(())
    }
}
