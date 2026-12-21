//! What the Control Center changes outside itself, each on a short thread of its own (live
//! only: `State` calls these only when `live`).
use glass_sys::quick;
use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};
/// One key of the shared settings file, retried like the bar's own saves.
fn save(key: &str, value: &str) -> bool {
    for attempt in 0..6 {
        match glass_core::shared().and_then(|mut s| s.set(key, value)) {
            Err(e) if e.kind() != std::io::ErrorKind::InvalidInput && attempt < 5 => {
                std::thread::sleep(Duration::from_millis(40 * (attempt + 1)))
            }
            result => return result.is_ok(),
        }
    }
    false
}
fn run(name: &str, job: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(job);
}
/// Serialize taps per control off the UI thread. If workers start out of order,
/// a late worker must never override a newer selection.
#[derive(Default)]
struct Latest {
    serial: Mutex<()>,
    version: std::sync::atomic::AtomicUsize,
}
impl Latest {
    fn run(
        &'static self,
        name: &str,
        job: impl FnOnce(mpsc::Sender<bool>) + Send + 'static,
    ) -> mpsc::Receiver<bool> {
        let (tx, rx) = mpsc::channel();
        use std::sync::atomic::Ordering::SeqCst;
        let ticket = self.version.fetch_add(1, SeqCst).wrapping_add(1);
        run(name, move || {
            if let Ok(_guard) = self.serial.lock()
                && self.version.load(SeqCst) == ticket
            {
                job(tx);
            }
        });
        rx
    }
}
pub(crate) fn appearance(mode: usize) -> mpsc::Receiver<bool> {
    static THEME: std::sync::LazyLock<Latest> = std::sync::LazyLock::new(Latest::default);
    THEME.run("cc-appearance", move |tx| {
        if save("appearance", quick::APPEARANCE[mode.min(2)]) {
            glass_sys::controls::system::request_appearance(mode.min(2), tx);
        }
    })
}
pub(crate) fn color(rgb: Option<u32>) -> mpsc::Receiver<bool> {
    use std::os::windows::process::CommandExt;
    static COLOR: std::sync::LazyLock<Latest> = std::sync::LazyLock::new(Latest::default);
    COLOR.run("cc-color", move |tx| {
        let Some(exe) = std::env::current_exe()
            .ok()
            .and_then(|e| Some(e.parent()?.join("ModePickerV2.exe")))
        else {
            return;
        };
        let arg = rgb.map_or_else(|| "restore".to_owned(), |v| format!("{:06x}", v & 0xffffff));
        let Ok(mut child) = std::process::Command::new(exe)
            .args(["--keyboard-color", &arg])
            .creation_flags(0x08000000)
            .spawn()
        else {
            return;
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let ok = loop {
            match child.try_wait() {
                Ok(Some(exit)) => break exit.success(),
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(30))
                }
                _ => {
                    // Only the dedicated, single-operation child we spawned. Never
                    // retry a possibly partially submitted report automatically.
                    let _ = child.kill();
                    let _ = child.try_wait();
                    break false;
                }
            }
        };
        let _ = tx.send(ok);
    })
}
pub(crate) fn keyboard(level: u8, ac: bool) -> mpsc::Receiver<bool> {
    static LIGHT: std::sync::LazyLock<Latest> = std::sync::LazyLock::new(Latest::default);
    LIGHT.run("cc-keyboard", move |tx| {
        let _ = tx.send(quick::set_keyboard_light(level, ac));
    })
}
/// After the Control Center has closed (its 120 ms exit and the next frame, V1 waited 380 ms),
/// so a capture never shows it and Windows' flyouts don't close it.
pub(crate) fn after_close(job: impl FnOnce() + Send + 'static) {
    run("cc-launch", move || {
        std::thread::sleep(Duration::from_millis(400));
        job()
    })
}
/// The Glass slider: every glass surface follows at once; saved once it rests (V1: 600 ms).
pub(crate) fn tint(level: u8) {
    glass_sys::tint::set(level);
    static SAVE: Mutex<Option<mpsc::Sender<u8>>> = Mutex::new(None);
    let Ok(mut tx) = SAVE.lock() else { return };
    if tx.as_ref().is_some_and(|t| t.send(level).is_ok()) {
        return;
    }
    let (t, rx) = mpsc::channel();
    let _ = t.send(level);
    *tx = Some(t);
    run("cc-tint", move || {
        while let Ok(mut v) = rx.recv() {
            while let Ok(next) = rx.recv_timeout(Duration::from_millis(600)) {
                v = next
            }
            save("glass_tint", &format!("{:.2}", f32::from(v) / 100.));
        }
    })
}
