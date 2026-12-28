//! One video or sound file, played inside the Dock's own window (Quick Look).
use std::{
    cell::{Cell, OnceCell, RefCell},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{Receiver, channel},
    },
    time::Duration,
};
pub use windows::UI::Composition::ContainerVisual as Layer;
use windows::{
    Foundation::{Size, TimeSpan, TypedEventHandler},
    Media::{
        Core::MediaSource,
        Playback::{IMediaPlaybackSource, MediaPlayer, MediaPlayerSurface},
    },
    Storage::StorageFile,
    UI::Composition::{CompositionStretch, SpriteVisual},
    Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState},
    core::{HSTRING, Result},
};
/// Stepping through files with an arrow held down opens none of those only passed by.
const SETTLE: Duration = Duration::from_millis(120);
/// The last frame stays up while its card fades out; then the decoder goes too.
const FADE: Duration = Duration::from_millis(300);

/// Where a player is now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub ready: bool,
    /// Windows cannot play this file.
    pub failed: bool,
    /// Only in the cloud: playing it would download it, so it is not opened.
    pub online: bool,
    pub playing: bool,
    /// Seconds.
    pub at: f64,
    pub length: f64,
    /// The picture; 0 for sound only.
    pub size: [u32; 2],
}
#[derive(Default)]
struct Flags {
    opened: AtomicBool,
    failed: AtomicBool,
    online: AtomicBool,
    playing: AtomicBool,
}
/// Dropped, it is silent at once and everything it held is given back.
/// (Its picture goes blank with the surface: that one stays as long as it is on show.)
struct Open(
    MediaPlayer,
    MediaSource,
    RefCell<Option<MediaPlayerSurface>>,
);
impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.0.Pause();
        let (player, source, surface) = (self.0.clone(), self.1.clone(), self.2.take());
        std::thread::spawn(move || {
            let _com = crate::status::Worker::new();
            std::thread::sleep(FADE);
            let _ = player.SetSource(None::<&IMediaPlaybackSource>);
            let _ = source.Close();
            drop(surface);
            let _ = player.Close();
        });
    }
}
fn open(path: &Path, flags: &Arc<Flags>, wake: impl Fn() + Send + Sync + 'static) -> Result<Open> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    let player = MediaPlayer::new()?;
    let open = Open(
        player,
        MediaSource::CreateFromStorageFile(&file)?,
        RefCell::default(),
    );
    let player = &open.0;
    player.SetAutoPlay(false)?;
    // Not one of Windows' "now playing" players: no media keys, no name on the lock screen.
    player.CommandManager()?.SetIsEnabled(false)?;
    let wake = Arc::new(wake);
    let (f, w) = (flags.clone(), wake.clone());
    player.MediaOpened(&TypedEventHandler::new(move |_, _| {
        f.opened.store(true, SeqCst);
        w();
        Ok(())
    }))?;
    let (f, w) = (flags.clone(), wake.clone());
    player.MediaFailed(&TypedEventHandler::new(move |_, _| {
        f.failed.store(true, SeqCst);
        w();
        Ok(())
    }))?;
    let f = flags.clone();
    player.MediaEnded(&TypedEventHandler::new(move |_, _| {
        f.playing.store(false, SeqCst);
        wake();
        Ok(())
    }))?;
    player.SetSource(&open.1)?;
    Ok(open)
}
/// A file opened on a thread of its own; `play` before it is there plays it once it is.
pub struct Clip {
    coming: Receiver<Open>,
    open: OnceCell<Open>,
    flags: Arc<Flags>,
    /// The screen is kept on for a playing video.
    video: bool,
    lit: Cell<bool>,
    drawn: RefCell<Option<SpriteVisual>>,
    /// The opening thread sees by it that nobody waits any more.
    _wanted: Arc<()>,
}
impl Clip {
    pub fn new(path: &Path, video: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, coming) = channel();
        let (flags, _wanted) = (Arc::new(Flags::default()), Arc::new(()));
        let (f, wanted, path) = (flags.clone(), Arc::downgrade(&_wanted), PathBuf::from(path));
        std::thread::spawn(move || {
            let _com = crate::status::Worker::new();
            std::thread::sleep(SETTLE);
            if wanted.strong_count() == 0 {
                return;
            }
            let wake = Arc::new(wake);
            let w = wake.clone();
            if only_online(&path) {
                f.online.store(true, SeqCst);
                f.failed.store(true, SeqCst);
                return wake();
            }
            match open(&path, &f, move || w()) {
                // (nobody there any more: it comes back here and is closed)
                Ok(open) => drop(tx.send(open)),
                Err(_) => f.failed.store(true, SeqCst),
            }
            wake();
        });
        Self {
            coming,
            open: OnceCell::new(),
            flags,
            video,
            lit: Cell::new(false),
            drawn: RefCell::default(),
            _wanted,
        }
    }
    fn player(&self) -> Option<&MediaPlayer> {
        if self.open.get().is_none()
            && let Ok(open) = self.coming.try_recv()
        {
            if self.flags.playing.load(SeqCst) {
                let _ = open.0.Play();
            }
            let _ = self.open.set(open);
        }
        self.open.get().map(|o| &o.0)
    }
    /// The screen stays on while a video plays; Windows forgets it with this thread.
    fn light(&self, on: bool) {
        if self.lit.replace(on) != on {
            let keep = if on {
                ES_CONTINUOUS | ES_DISPLAY_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            // SAFETY: a flag on this thread, no pointers.
            unsafe { SetThreadExecutionState(keep) };
        }
    }
    pub fn now(&self) -> Now {
        let read = |p: &MediaPlayer| -> Result<Now> {
            let s = p.PlaybackSession()?;
            let seconds = |t: TimeSpan| t.Duration as f64 / 1e7;
            Ok(Now {
                ready: true,
                at: seconds(s.Position()?),
                length: seconds(s.NaturalDuration()?),
                size: [s.NaturalVideoWidth()?, s.NaturalVideoHeight()?],
                ..Default::default()
            })
        };
        let opened = self.flags.opened.load(SeqCst);
        let mut now = match self.player().filter(|_| opened) {
            Some(p) => read(p).unwrap_or_default(),
            None => Now::default(),
        };
        now.failed = self.flags.failed.load(SeqCst);
        now.online = self.flags.online.load(SeqCst);
        now.playing = self.flags.playing.load(SeqCst) && !now.failed;
        self.light(self.video && now.playing);
        now
    }
    pub fn play(&self) {
        let now = self.now();
        if now.ready && now.length > 0. && now.at >= now.length - 0.1 {
            self.seek(0.);
        }
        self.flags.playing.store(true, SeqCst);
        if let Some(p) = self.player() {
            let _ = p.Play();
        }
        self.light(self.video);
    }
    pub fn pause(&self) {
        self.flags.playing.store(false, SeqCst);
        if let Some(p) = self.player() {
            let _ = p.Pause();
        }
        self.light(false);
    }
    pub fn seek(&self, to: f64) {
        if let Some(s) = self.player().and_then(|p| p.PlaybackSession().ok()) {
            let _ = s.SetPosition(TimeSpan {
                Duration: (to.max(0.) * 1e7) as i64,
            });
        }
    }
    /// Draws the picture into `layer`; again on the same layer it does nothing.
    pub fn show(&self, layer: &Layer) -> Result<()> {
        let Some(player) = self.player() else {
            return Ok(());
        };
        let drawn = self.drawn.borrow().clone();
        if drawn.is_some_and(|v| v.Parent().is_ok_and(|p| p == *layer)) {
            return Ok(());
        }
        let (c, size) = (layer.Compositor()?, layer.Size()?);
        player.SetSurfaceSize(Size {
            Width: size.X,
            Height: size.Y,
        })?;
        let surface = player.GetSurface(&c)?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface.CompositionSurface()?)?;
        brush.SetStretch(CompositionStretch::Fill)?;
        let picture = c.CreateSpriteVisual()?;
        picture.SetSize(size)?;
        picture.SetBrush(&brush)?;
        // (a layer that came back on its way out still has the picture of the player before)
        layer.Children()?.RemoveAll()?;
        layer.Children()?.InsertAtTop(&picture)?;
        if let Some(open) = self.open.get() {
            open.2.replace(Some(surface));
        }
        self.drawn.replace(Some(picture));
        Ok(())
    }
}
impl Drop for Clip {
    fn drop(&mut self) {
        self.light(false);
    }
}
fn only_online(path: &Path) -> bool {
    crate::pilot_data::offline(&HSTRING::from(path))
}
#[test]
fn an_online_only_file_is_never_opened() {
    use windows::Win32::Storage::FileSystem::*;
    let path = std::env::temp_dir().join(format!("glass-offline-{}.mp4", std::process::id()));
    std::fs::write(&path, b"x").expect("temp file");
    let name = HSTRING::from(path.as_path());
    // SAFETY: attribute changes on our own temp file.
    unsafe { SetFileAttributesW(&name, FILE_ATTRIBUTE_OFFLINE) }.expect("attribute");
    let clip = Clip::new(&path, true, || {});
    let start = std::time::Instant::now();
    while !clip.now().failed && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let now = clip.now();
    // SAFETY: as above, back to normal so it can be deleted.
    let _ = unsafe { SetFileAttributesW(&name, FILE_ATTRIBUTE_NORMAL) };
    let _ = std::fs::remove_file(&path);
    assert!(now.online && now.failed && !now.ready);
}
