//! Reads the laptop's sockets off the bar's thread, only when something may have changed.
use glass_sys::ports::Ports;
use std::sync::{Arc, Mutex, mpsc};

pub(crate) struct PortFeed {
    ask: mpsc::SyncSender<()>,
    seen: Arc<Mutex<Option<Ports>>>,
}
impl PortFeed {
    /// `wake` must be made on the thread that waits (the bar's own). The thread ends with the feed.
    pub(crate) fn start(
        wake: impl Fn() + Send + 'static,
        read: impl Fn() -> Ports + Send + 'static,
    ) -> Option<Self> {
        let (ask, asked) = mpsc::sync_channel(1);
        let seen = Arc::new(Mutex::new(None));
        let out = seen.clone();
        std::thread::Builder::new()
            .name("glass-ports".into())
            .spawn(move || {
                while asked.recv().is_ok() {
                    let ports = read();
                    let Ok(mut slot) = out.lock() else { return };
                    *slot = Some(ports);
                    drop(slot);
                    wake();
                }
            })
            .ok()?;
        Some(Self { ask, seen })
    }
    /// Asked again while a read waits: one read serves both.
    pub(crate) fn ask(&self) {
        let _ = self.ask.try_send(());
    }
    pub(crate) fn take(&self) -> Option<Ports> {
        self.seen.lock().ok()?.take()
    }
}
#[test]
fn a_question_brings_one_reading_and_a_wake() {
    let (woke, wakes) = mpsc::channel();
    let ports = Ports {
        ac: Some(true),
        ..Default::default()
    };
    let feed = PortFeed::start(move || _ = woke.send(()), move || ports).expect("thread");
    assert!(feed.take().is_none());
    feed.ask();
    wakes
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("wake");
    assert_eq!(feed.take(), Some(ports));
    assert!(feed.take().is_none());
    drop(feed);
    // The thread and its wake are gone.
    assert!(wakes.recv().is_err());
}
