//! The client of ModePicker's admin helper: one fixed line over its pipe, one line back, and only
//! after checking who answers. Shared by ModePicker and Glass's energy log reader; the server and
//! what each line may do live in modepicker's `helper`.
use std::io::{BufRead as _, Read as _, Write as _};
use std::os::windows::{fs::OpenOptionsExt as _, io::AsRawHandle as _};
use std::path::{Path, PathBuf};
use windows::Win32::{
    Foundation::*,
    Security::{Authorization::ConvertSidToStringSidW, *},
    Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT},
    System::{Pipes::*, Threading::*},
};
use windows::core::{HSTRING, PWSTR};

/// How long a client waits for the helper's one pipe: an energy log takes it about 8 s.
const WAIT_MS: u32 = 15_000;

pub fn real(p: &Path) -> Option<PathBuf> {
    let r = std::fs::canonicalize(p).ok()?;
    let s = r.to_string_lossy();
    Some(PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)))
}
pub fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

pub fn image_of(pid: u32) -> Option<PathBuf> {
    // SAFETY: a query-only handle, closed here; the name buffer is sized and its length used.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        ok.ok()?;
        real(Path::new(&String::from_utf16_lossy(&b[..n as usize])))
    }
}

pub fn sid_text(sid: PSID) -> Option<String> {
    let mut s = PWSTR::null();
    // SAFETY: a valid SID in; the string is copied, then freed once.
    unsafe {
        ConvertSidToStringSidW(sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}
/// A process's user as an SID string, and whether it runs elevated.
fn token_of(process: HANDLE) -> Option<(String, bool)> {
    // SAFETY: the process's token, closed here; buffers sized by the first query.
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut t).ok()?;
        let mut need = 0;
        let _ = GetTokenInformation(t, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
        let user =
            GetTokenInformation(t, TokenUser, Some(buf.as_mut_ptr().cast()), need, &mut need);
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        let elevated = GetTokenInformation(
            t,
            TokenElevation,
            Some((&raw mut e).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        )
        .is_ok()
            && e.TokenIsElevated != 0;
        let _ = CloseHandle(t);
        user.ok()?;
        let sid = sid_text((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)?;
        Some((sid, elevated))
    }
}
/// This process's user and elevation.
pub fn token() -> Option<(String, bool)> {
    // SAFETY: the pseudo handle of this process needs no closing.
    token_of(unsafe { GetCurrentProcess() })
}
/// Another process's user (the pipe's other end).
pub fn user_of_pid(pid: u32) -> Option<String> {
    // SAFETY: a query-only handle, closed here.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let t = token_of(h);
        let _ = CloseHandle(h);
        Some(t?.0)
    }
}
pub fn pipe_name() -> Option<String> {
    Some(format!(
        r"\\.\pipe\GlassV2.ModePicker.Helper.{}",
        token()?.0
    ))
}

// Only an absent pipe means the optional helper is offline. A busy instance
// or an access failure must not turn an ordinary request into another UAC prompt.
pub fn pipe_unavailable(error: WIN32_ERROR) -> Option<Result<String, String>> {
    match error {
        ERROR_FILE_NOT_FOUND => None,
        ERROR_PIPE_BUSY | ERROR_SEM_TIMEOUT => Some(Err("helper busy".into())),
        _ => Some(Err("helper unavailable".into())),
    }
}
/// Sends `line` to the helper, which must be `server` run by this same user. None: no helper runs
/// (its pipe is absent). Never starts anything and never asks Windows for admin rights.
pub fn ask(line: &str, server: &Path) -> Option<Result<String, String>> {
    let name = pipe_name()?;
    // SAFETY: waits for a free instance of an existing pipe; an absent one answers at once.
    if !unsafe { WaitNamedPipeW(&HSTRING::from(name.as_str()), WAIT_MS) }.as_bool() {
        // SAFETY: read the calling thread's error immediately after the failed wait.
        return pipe_unavailable(unsafe { GetLastError() });
    }
    Some(talk(&name, line, server))
}
fn talk(name: &str, line: &str, server: &Path) -> Result<String, String> {
    // Identification only: the helper can't act as us with our token. The single instance can
    // have been claimed by another caller since the wait.
    let mut pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .security_qos_flags((SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION).0)
        .open(name)
        .map_err(|_| "helper unavailable")?;
    let mut pid = 0;
    // SAFETY: our own open pipe; writes one u32.
    let got_pid = unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut pid) };
    // The other end must be the expected exe run by this same user, not a program (or another
    // user's copy of ModePicker) that took the name.
    let ours = got_pid.is_ok()
        && image_of(pid)
            .zip(real(server))
            .is_some_and(|(s, o)| same(&s, &o))
        && user_of_pid(pid).is_some_and(|u| token().is_some_and(|t| t.0 == u));
    if !ours {
        return Err("not our helper".into());
    }
    let mut answer = String::new();
    writeln!(pipe, "{line}")
        .and_then(|_| std::io::BufReader::new(pipe.take(1024)).read_line(&mut answer))
        .map_err(|_| "no answer")?;
    match answer.strip_suffix('\n') {
        Some(l) if l.starts_with("ok") => Ok(l.into()),
        Some(l) => Err(l.into()),
        None => Err("no answer".into()),
    }
}
