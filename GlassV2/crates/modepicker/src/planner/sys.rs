//! The Windows calls the planner needs: tools, registry, Credential Manager, the Gemini HTTPS
//! transport. Errors carry no paths, names or keys.
use super::ai::{ENDPOINT, Fail, LIMIT, Net};
use super::scrub::looks_like_key;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant, SystemTime};
use windows::{
    Win32::{
        Foundation::*,
        Networking::WinHttp::*,
        Security::Authentication::Identity::{GetUserNameExW, NameDisplay},
        Security::Credentials::*,
        System::{
            Com::CoTaskMemFree,
            Diagnostics::ToolHelp::*,
            Registry::*,
            RemoteDesktop::ProcessIdToSessionId,
            SystemInformation::{
                GetLocalTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
            },
            Threading::{GetCurrentProcessId, OpenProcess, PROCESS_TERMINATE, TerminateProcess},
        },
        UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

// ---- Tools ----

fn system_path(exe: &str) -> PathBuf {
    // Full System32 path, so a same-named file next to the app can't stand in for the tool.
    std::env::var_os("SystemRoot")
        .map(|r| Path::new(&r).join("System32").join(exe))
        .filter(|p| p.exists())
        .unwrap_or_else(|| exe.into())
}

/// Runs a tool hidden and returns its output, or None after `ms` (it is then ended).
pub(crate) fn tool(exe: &str, args: &[&str], ms: u64) -> Option<Vec<u8>> {
    use std::os::windows::process::CommandExt;
    let mut child = Command::new(system_path(exe))
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out.read_to_end(&mut b);
        let _ = tx.send(b);
    });
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    rx.recv_timeout(Duration::from_secs(2)).ok()
}

pub(crate) fn tool_text(exe: &str, args: &[&str], ms: u64) -> String {
    tool(exe, args, ms).map_or_else(String::new, |b| String::from_utf8_lossy(&b).into_owned())
}

pub(crate) fn powershell(script: &str, ms: u64) -> Option<String> {
    let full = format!(
        "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[Text.Encoding]::UTF8;{script}"
    );
    let bytes: Vec<u8> = full.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let args = [
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &base64(&bytes),
    ];
    tool(r"WindowsPowerShell\v1.0\powershell.exe", &args, ms)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() {
                T[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    s
}

/// Opens a file through Explorer, so it opens as the signed-in user even from an elevated app.
pub(crate) fn open(path: &Path) {
    let explorer = std::env::var_os("SystemRoot").map_or_else(
        || "explorer.exe".into(),
        |r| Path::new(&r).join("explorer.exe"),
    );
    let _ = Command::new(explorer).arg(path).spawn();
}

pub(crate) fn local_time() -> String {
    // SAFETY: no arguments; returns a value.
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
    )
}
pub(crate) fn uptime_ms() -> u64 {
    // SAFETY: no arguments.
    unsafe { GetTickCount64() }
}
/// (total, free, commit total, commit free) in MB.
pub(crate) fn memory_mb() -> Option<(u64, u64, u64, u64)> {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: a sized, writable struct for one synchronous call.
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    let mb = |v: u64| v / 1_048_576;
    Some((
        mb(m.ullTotalPhys),
        mb(m.ullAvailPhys),
        mb(m.ullTotalPageFile),
        mb(m.ullAvailPageFile),
    ))
}

pub(crate) fn documents() -> Option<PathBuf> {
    known_folder(&FOLDERID_Documents)
}

/// A shell folder where it really is (Documents or Desktop may live in OneDrive).
pub(crate) fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: the returned buffer is copied, then freed once with CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

// ---- Files (V1 Optimizer.CleanTree) ----

const REPARSE: u32 = 0x400;
const DIRECTORY: u32 = 0x10;

/// Where a folder really is once every link on the way is followed.
fn final_path(p: &Path) -> Option<String> {
    let s = std::fs::canonicalize(p)
        .ok()?
        .to_string_lossy()
        .into_owned();
    let s = match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned(),
    };
    Some(s.trim_end_matches('\\').to_owned())
}

/// Deletes files under `root` both created and changed before `cutoff`, skipping files in use;
/// folders stay, and folder links are never followed, at the root or below (this may run as
/// admin on folders the user can change). Returns the bytes freed.
pub(crate) fn clean_tree(root: &Path, cutoff: SystemTime) -> u64 {
    use std::os::windows::fs::MetadataExt;
    let Ok(m) = std::fs::symlink_metadata(root) else {
        return 0;
    };
    if !m.is_dir() || m.file_attributes() & REPARSE != 0 {
        return 0;
    }
    let full = std::path::absolute(root)
        .map(|p| p.to_string_lossy().trim_end_matches('\\').to_lowercase());
    let Some(real) = final_path(root).filter(|r| full.is_ok_and(|f| f == r.to_lowercase())) else {
        return 0;
    };
    let under = format!("{}\\", real.to_lowercase());
    let inside =
        |p: &Path| final_path(p).is_some_and(|r| (r.to_lowercase() + "\\").starts_with(&under));
    let (mut freed, mut pending) = (0, vec![root.to_path_buf()]);
    while let Some(dir) = pending.pop() {
        // Looked at again now: a folder swapped for a junction since it was queued is not followed.
        let fresh =
            std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_attributes() & REPARSE == 0);
        if !fresh || !inside(&dir) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let a = m.file_attributes();
            if a & DIRECTORY != 0 {
                if a & REPARSE == 0 && inside(&e.path()) {
                    pending.push(e.path());
                }
                continue;
            }
            let old = |t: std::io::Result<SystemTime>| t.is_ok_and(|t| t <= cutoff);
            if old(m.modified()) && old(m.created()) && std::fs::remove_file(e.path()).is_ok() {
                freed += m.len();
            }
        }
    }
    freed
}

// ---- Processes ----

fn session_of(pid: u32) -> Option<u32> {
    let mut s = 0;
    // SAFETY: writes one u32.
    unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
}

fn explorer_pids(session: u32) -> Vec<u32> {
    let mut out = Vec::new();
    // SAFETY: the snapshot handle is closed below; the entry is sized as the API requires.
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
            let n = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case("explorer.exe")
                && session_of(e.th32ProcessID) == Some(session)
            {
                out.push(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Ends this session's Explorer (folder windows close, copies stop); Windows starts a new one.
/// True only when an Explorer with a NEW process id is running.
pub(crate) fn restart_explorer() -> bool {
    // SAFETY: no arguments.
    let Some(session) = session_of(unsafe { GetCurrentProcessId() }) else {
        return false;
    };
    let old = explorer_pids(session);
    for &pid in &old {
        // SAFETY: the handle is closed after one terminate call.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
    (0..24).any(|_| {
        std::thread::sleep(Duration::from_millis(500));
        explorer_pids(session).iter().any(|p| !old.contains(p))
    })
}

// ---- Registry ----

pub(crate) struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: an open key owned by this value, closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
fn hive(user: bool) -> HKEY {
    if user {
        HKEY_CURRENT_USER
    } else {
        HKEY_LOCAL_MACHINE
    }
}
impl Key {
    fn open_in(root: HKEY, path: &str) -> Option<Self> {
        let mut k = HKEY::default();
        // SAFETY: the name outlives the call; the key is owned by the returned value.
        unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut k) }
            .ok()
            .ok()?;
        Some(Self(k))
    }
    /// HKCU when `user`, else HKLM; read only.
    pub(crate) fn open(user: bool, path: &str) -> Option<Self> {
        Self::open_in(hive(user), path)
    }
    pub(crate) fn create(user: bool, path: &str) -> Option<Self> {
        let mut k = HKEY::default();
        // SAFETY: as open.
        unsafe {
            RegCreateKeyExW(
                hive(user),
                &HSTRING::from(path),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                None,
                &mut k,
                None,
            )
        }
        .ok()
        .ok()?;
        Some(Self(k))
    }
    fn names(&self, values: bool) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = vec![0u16; 16384];
        for i in 0.. {
            let mut len = buf.len() as u32;
            let name = Some(PWSTR(buf.as_mut_ptr()));
            // SAFETY: `len` is the buffer's size in characters; nothing else is written.
            let r = unsafe {
                if values {
                    RegEnumValueW(self.0, i, name, &mut len, None, None, None, None)
                } else {
                    RegEnumKeyExW(self.0, i, name, &mut len, None, None, None, None)
                }
            };
            if r != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }
    pub(crate) fn value_names(&self) -> Vec<String> {
        self.names(true)
    }
    fn raw(&self, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
        let name = HSTRING::from(name);
        let (mut ty, mut len) = (REG_VALUE_TYPE::default(), 0u32);
        // SAFETY: first call asks the size only; the second writes at most `len` bytes.
        unsafe {
            RegQueryValueExW(self.0, &name, None, Some(&mut ty), None, Some(&mut len))
                .ok()
                .ok()?;
            let mut buf = vec![0u8; len as usize];
            RegQueryValueExW(
                self.0,
                &name,
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
            .ok()
            .ok()?;
            buf.truncate(len as usize);
            Some((ty, buf))
        }
    }
    pub(crate) fn string(&self, name: &str) -> Option<String> {
        let (_, b) = self
            .raw(name)
            .filter(|(ty, _)| *ty == REG_SZ || *ty == REG_EXPAND_SZ)?;
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        Some(
            String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_owned(),
        )
    }
    pub(crate) fn binary(&self, name: &str) -> Option<Vec<u8>> {
        self.raw(name)
            .filter(|(ty, _)| *ty == REG_BINARY)
            .map(|(_, b)| b)
    }
    pub(crate) fn set_binary(&self, name: &str, data: &[u8]) -> bool {
        // SAFETY: the name and data outlive the call.
        unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, REG_BINARY, Some(data)) }
            .is_ok()
    }
    pub(crate) fn dword(&self, name: &str) -> Option<u32> {
        let (ty, b) = self.raw(name)?;
        (ty == REG_DWORD && b.len() == 4).then(|| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub(crate) fn qword(&self, name: &str) -> Option<u64> {
        let (ty, b) = self.raw(name)?;
        if ty != REG_QWORD {
            return None;
        }
        Some(u64::from_le_bytes(b.get(..8)?.try_into().ok()?))
    }
    pub(crate) fn set_dword(&self, name: &str, v: u32) -> bool {
        // SAFETY: the name and data outlive the call.
        unsafe {
            RegSetValueExW(
                self.0,
                &HSTRING::from(name),
                None,
                REG_DWORD,
                Some(&v.to_le_bytes()),
            )
        }
        .is_ok()
    }
    pub(crate) fn set_string(&self, name: &str, v: &str) -> bool {
        let b: Vec<u8> = v
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        // SAFETY: the name and data outlive the call.
        unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, REG_SZ, Some(&b)) }.is_ok()
    }
    pub(crate) fn delete_value(&self, name: &str) -> bool {
        // SAFETY: the name outlives the call.
        unsafe { RegDeleteValueW(self.0, &HSTRING::from(name)) }.is_ok()
    }
    /// Each subkey's value `value`, read by `get`.
    pub(crate) fn each_sub<T>(user: bool, path: &str, get: impl Fn(&Key) -> Option<T>) -> Vec<T> {
        let Some(k) = Self::open(user, path) else {
            return Vec::new();
        };
        k.names(false)
            .iter()
            .filter_map(|s| Self::open_in(k.0, s))
            .filter_map(|s| get(&s))
            .collect()
    }
}

// ---- Names to mask (V1 Scrub) ----

/// The name Windows shows for this account and its first word; none for a local account.
pub(crate) fn display_names() -> Vec<String> {
    let mut buf = [0u16; 256];
    let mut size = buf.len() as u32;
    // SAFETY: `size` is the buffer's length in characters.
    if !unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut size) }
        || size == 0
    {
        return Vec::new();
    }
    let name = String::from_utf16_lossy(&buf[..(size as usize).min(buf.len())]);
    let first = name.split(' ').next().unwrap_or_default().to_owned();
    if first == name {
        vec![name]
    } else {
        vec![name, first]
    }
}

/// Paired Bluetooth devices' names ("Name's AirPods"); needs admin, else none.
pub(crate) fn bluetooth_names() -> Vec<String> {
    Key::each_sub(
        false,
        r"SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters\Devices",
        |k| {
            k.binary("Name").map(|b| {
                String::from_utf8_lossy(&b)
                    .trim_end_matches('\0')
                    .to_owned()
            })
        },
    )
}

/// The networks this PC has seen: the registry (needs no location access), netsh as well.
pub(crate) fn wifi_names() -> Vec<String> {
    let mut names = Key::each_sub(
        false,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\NetworkList\Profiles",
        |k| k.string("ProfileName").filter(|n| !n.trim().is_empty()),
    );
    let after = |l: &str, label: &str| {
        let v = l
            .trim()
            .strip_prefix(label)?
            .trim_start()
            .strip_prefix(':')?
            .trim();
        (!v.is_empty()).then(|| v.to_owned())
    };
    let profiles = tool_text("netsh.exe", &["wlan", "show", "profiles"], 5000);
    names.extend(
        profiles
            .lines()
            .filter_map(|l| after(l, "All User Profile").or_else(|| after(l, "User Profile"))),
    );
    let now = tool_text("netsh.exe", &["wlan", "show", "interfaces"], 5000);
    names.extend(now.lines().find_map(|l| after(l, "SSID")));
    names
}

// ---- Gemini key and transport ----

const TARGET: PCWSTR = w!("ModePicker Gemini");

fn read_key() -> Option<Vec<u8>> {
    let mut record = null_mut();
    // SAFETY: constant target, one API-owned record; the blob is copied, wiped and freed.
    unsafe {
        CredReadW(TARGET, CRED_TYPE_GENERIC, None, &mut record).ok()?;
        let r = &*record;
        let key = (!r.CredentialBlob.is_null() && r.CredentialBlobSize > 0).then(|| {
            let blob =
                std::slice::from_raw_parts_mut(r.CredentialBlob, r.CredentialBlobSize as usize);
            let k = blob.to_vec();
            blob.fill(0);
            k
        });
        CredFree(record.cast());
        key
    }
}

/// Is a Gemini key saved (V1's credential "ModePicker Gemini", this Windows user only).
pub fn key_saved() -> bool {
    read_key().is_some_and(|mut k| {
        k.fill(0);
        true
    })
}

/// Saves the key, or removes it with None. Refuses anything that isn't key-shaped.
pub fn set_key(value: Option<&str>) -> bool {
    let Some(v) = value.filter(|v| !v.is_empty()) else {
        // SAFETY: constant target.
        return unsafe { CredDeleteW(TARGET, CRED_TYPE_GENERIC, None) }
            .map_or_else(|e| e.code() == ERROR_NOT_FOUND.to_hresult(), |_| true);
    };
    if !looks_like_key(v) {
        return false;
    }
    let mut blob = v.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(TARGET.0.cast_mut()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: every pointer refers to live storage for this synchronous call.
    let ok = unsafe { CredWriteW(&cred, 0) }.is_ok();
    blob.fill(0);
    ok
}

/// HTTPS POST to Gemini's one endpoint. The key goes in a header, never in the URL or a log.
pub struct Live {
    timeout_ms: u32,
}
impl Default for Live {
    fn default() -> Self {
        Self { timeout_ms: 8000 }
    }
}
impl Net for Live {
    fn has_key(&self) -> bool {
        key_saved()
    }
    fn set_timeout(&mut self, ms: u32) {
        self.timeout_ms = ms;
    }
}
impl gemini::Transport for Live {
    type Error = Fail;
    type Body = Cursor<Vec<u8>>;
    fn post(&mut self, endpoint: &str, json: &str) -> Result<Self::Body, Fail> {
        if endpoint != ENDPOINT {
            return Err(Fail::Offline);
        }
        let mut key = read_key().ok_or(Fail::NoKey)?;
        // A stored value that isn't key-shaped could carry header text: treat it as rejected.
        let shaped = std::str::from_utf8(&key).is_ok_and(looks_like_key);
        let mut header: Vec<u16> = "Content-Type: application/json\r\nx-goog-api-key: "
            .encode_utf16()
            .chain(key.iter().map(|&b| b as u16))
            .collect();
        key.fill(0);
        let r = if shaped {
            send(&header, json.as_bytes(), self.timeout_ms)
        } else {
            Err(Fail::Status(401))
        };
        header.fill(0);
        r
    }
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
fn handle(h: *mut core::ffi::c_void) -> Result<Handle, Fail> {
    if h.is_null() {
        Err(Fail::Offline)
    } else {
        Ok(Handle(h))
    }
}

fn send(header: &[u16], body: &[u8], ms: u32) -> Result<Cursor<Vec<u8>>, Fail> {
    let begun = Instant::now();
    let t = ms as i32;
    let off = |_| Fail::Offline;
    // SAFETY: strings and buffers stay alive through synchronous calls; handles drop in reverse
    // order; reads are bounded by the buffer and LIMIT.
    unsafe {
        let session = handle(WinHttpOpen(
            w!("ModePicker"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, t, t, t, t).map_err(off)?;
        let connection = handle(WinHttpConnect(
            session.0,
            w!("generativelanguage.googleapis.com"),
            443,
            0,
        ))?;
        let request = handle(WinHttpOpenRequest(
            connection.0,
            w!("POST"),
            w!("/v1beta/models/gemini-flash-lite-latest:generateContent"),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        // No cookies and no redirects: every byte comes from Google's endpoint.
        let flags = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&flags.to_ne_bytes()),
        )
        .map_err(off)?;
        let len = body.len() as u32;
        WinHttpSendRequest(
            request.0,
            Some(header),
            Some(body.as_ptr().cast()),
            len,
            len,
            0,
        )
        .map_err(off)?;
        WinHttpReceiveResponse(request.0, null_mut()).map_err(off)?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            null_mut(),
        )
        .map_err(off)?;
        if status != 200 {
            return Err(Fail::Status(status.min(u16::MAX as u32) as u16));
        }
        let mut out = Vec::new();
        let mut buf = [0u8; 16384];
        // One overall deadline: a server trickling bytes can't hold the worker.
        while out.len() as u64 <= LIMIT {
            if begun.elapsed() > Duration::from_millis(ms as u64) {
                return Err(Fail::Offline);
            }
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                .map_err(off)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        Ok(Cursor::new(out))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_known_values() {
        for (raw, enc) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(super::base64(raw.as_bytes()), enc);
        }
    }
}
