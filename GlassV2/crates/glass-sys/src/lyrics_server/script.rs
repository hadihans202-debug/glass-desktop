//! Only an owner-configured absolute local file. Never infer a command from song text.
use std::{
    io::Read,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Component, Path, Prefix},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Security::*,
    System::{Diagnostics::ToolHelp::*, JobObjects::*, Threading::*},
};

fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: callers transfer a fresh successful Win32 handle exactly once.
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}
pub fn elevated() -> Option<bool> {
    // SAFETY: handle owners cover all calls. Only query our own elevation and configure an unnamed job.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let _token = owned(token);
        let mut level = TOKEN_ELEVATION::default();
        let mut len = 0;
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut level).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .ok()?;
        Some(level.TokenIsElevated != 0)
    }
}
fn job() -> Option<OwnedHandle> {
    if elevated()? {
        return None;
    }
    // SAFETY: new unnamed job and a size-matched lifetime policy.
    unsafe {
        let handle = CreateJobObjectW(None, None).ok()?;
        let guard = owned(handle);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
        .ok()?;
        Some(guard)
    }
}
pub(crate) fn start(child: &std::process::Child, job: &OwnedHandle) -> Option<()> {
    // SAFETY: only the freshly spawned suspended child's initial thread may resume.
    // Parent retains the process and job handles until completion.
    unsafe {
        AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
            .ok()?;
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).ok()?;
        let _guard = owned(snap);
        let mut t = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        Thread32First(snap, &mut t).ok()?;
        loop {
            if t.th32OwnerProcessID == child.id() {
                let thread = OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                    false,
                    t.th32ThreadID,
                )
                .ok()?;
                let _thread = owned(thread);
                return (GetProcessIdOfThread(thread) == child.id() && ResumeThread(thread) == 1)
                    .then_some(());
            }
            Thread32Next(snap, &mut t).ok()?;
        }
    }
}
fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() && !r#""&|<>^%!"#.contains(*c))
        .collect()
}
fn command(path: &Path, song: [&str; 4]) -> Option<Command> {
    if !path.is_absolute()
        || !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        || !path.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot")?).join("System32");
    let batch = matches!(ext.as_str(), "cmd" | "bat");
    let mut c = match ext.as_str() {
        "exe" => Command::new(path),
        "py" => {
            let paths = std::env::var_os("PATH")?;
            let python = ["py.exe", "python.exe"].into_iter().find_map(|name| {
                std::env::split_paths(&paths)
                    .filter(|d| {
                        d.is_absolute()
                            && !d
                                .components()
                                .any(|c| c.as_os_str().eq_ignore_ascii_case("WindowsApps"))
                    })
                    .map(|d| d.join(name))
                    .find(|p| p.is_file())
            })?;
            let mut c = Command::new(python);
            c.env("PYTHONUTF8", "1")
                .env("PYTHONIOENCODING", "utf-8")
                .arg(path);
            c
        }
        "ps1" => {
            let mut c = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(path);
            c
        }
        "bat" | "cmd" => {
            let file = path.file_name()?.to_str()?;
            if file != clean(file) {
                return None;
            }
            let mut c = Command::new(system.join("cmd.exe"));
            c.raw_arg(format!(r#"/d /v:off /s /c "chcp 65001 >nul & ".\{file}"""#));
            c
        }
        _ => return None,
    };
    if matches!(ext.as_str(), "exe" | "py") {
        c.args(song);
    }
    for (key, value) in [
        "GLASS_ARTIST",
        "GLASS_TITLE",
        "GLASS_DURATION",
        "GLASS_ALBUM",
    ]
    .into_iter()
    .zip(song)
    {
        c.env(
            key,
            if batch {
                clean(value)
            } else {
                value.to_owned()
            },
        );
    }
    c.current_dir(path.parent()?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0 | CREATE_SUSPENDED.0);
    Some(c)
}
pub fn fetch(
    path: &Path,
    artist: &str,
    title: &str,
    seconds: u64,
    album: &str,
    cancel: &AtomicBool,
) -> Option<String> {
    let mut cmd = command(path, [artist, title, &seconds.to_string(), album])?;
    run(&mut cmd, cancel, Duration::from_secs(8))
}
fn run(cmd: &mut Command, cancel: &AtomicBool, limit: Duration) -> Option<String> {
    let until = Instant::now() + limit;
    let job = job()?;
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    let mut child = cmd.spawn().ok()?;
    if start(&child, &job).is_none() {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let pipe = child.stdout.take()?;
    let reader = std::thread::Builder::new()
        .spawn(move || {
            let mut bytes = Vec::new();
            pipe.take(1_048_577).read_to_end(&mut bytes).ok()?;
            (bytes.len() <= 1_048_576).then_some(bytes)
        })
        .ok()?;
    loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= until {
            return None;
        }
        if let Some(status) = child.try_wait().ok()? {
            drop(job);
            if !status.success() {
                return None;
            }
            let data = reader.join().ok()??;
            let _com = crate::status::Worker::new().ok()?;
            return super::response(decode(&data)?.trim_start_matches('\u{feff}'));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn decode(data: &[u8]) -> Option<String> {
    use windows::Win32::Globalization::*;
    if let Ok(s) = std::str::from_utf8(data) {
        return Some(s.to_owned());
    }
    let mut units = vec![0u16; data.len()];
    // SAFETY: detect the system OEM code page only after strict UTF-8 fails.
    // The binding derives input and output lengths from both slices.
    let count =
        unsafe { MultiByteToWideChar(CP_OEMCP, Default::default(), data, Some(&mut units)) };
    (count > 0).then(|| String::from_utf16_lossy(&units[..count as usize]))
}
#[test]
fn text_encodings() {
    assert_eq!(decode("Café 日本".as_bytes()).as_deref(), Some("Café 日本"));
    assert!(decode(b"test\x82").is_some_and(|s| s.starts_with("test")));
}
#[test]
fn own_fixture_only() {
    assert_eq!(clean("A&|<B>^%!"), "AB");
    // The production worker deliberately refuses to start under an elevated token.
    if elevated().expect("query test token") {
        assert!(job().is_none());
        return;
    }
    let dir = std::env::current_exe()
        .expect("test")
        .parent()
        .expect("build")
        .to_owned();
    let path = dir.join(format!("lyrics fixture {}.cmd", std::process::id()));
    let cancel = AtomicBool::new(false);
    let invoke = || fetch(&path, "artist", "A&|<B>^%!", 45, "album", &cancel);
    std::fs::write(
        &path,
        "@echo off\r\necho [00:01]%GLASS_TITLE% %GLASS_DURATION%\r\n",
    )
    .expect("fixture");
    // A test runner can restrict nested jobs. Check that we fail closed there.
    if job().is_none() {
        assert!(invoke().is_none());
        std::fs::remove_file(path).expect("cleanup");
        return;
    }
    assert_eq!(invoke().as_deref(), Some("[00:01]AB 45"));
    std::fs::write(&path, "@exit /b 1\r\n").expect("fixture");
    assert!(invoke().is_none());
    std::fs::write(
        &path,
        "@echo off\r\npowershell.exe -NoProfile -NonInteractive -Command Start-Sleep -Seconds 4\r\necho late\r\n",
    )
    .expect("fixture");
    let mut cmd = command(&path, ["", "", "0", ""]).expect("fixture command");
    let t = Instant::now();
    assert!(run(&mut cmd, &cancel, Duration::from_millis(120)).is_none());
    assert!(t.elapsed() < Duration::from_secs(2));
    std::fs::remove_file(path).expect("test fixture cleanup");
}
