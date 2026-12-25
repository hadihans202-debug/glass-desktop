//! Mission Control's first picture has the real names and icons: what was read for an app once is
//! kept for the shell's life, and a list with an app never seen before waits for the reader's
//! second list (it sends a quick one first, with file names and no icon) for a moment.
use super::*;
use glass_sys::{desktop::dock::Identity, pilot_data::Image};
use std::sync::Mutex;

/// Reading one new app takes 10-60 ms; past this its letter shows after all.
const HOLD: Duration = Duration::from_millis(150);
/// About 37 KB each, shared with the reader.
const LIMIT: usize = 48;
type Look = (Identity, String, Option<Image>);
type List = (Vec<Source>, Option<sys::desktops::Strip>);
static LOOKS: Mutex<Vec<Look>> = Mutex::new(vec![]);

/// Give each window what is known of its app; false: one is new.
fn dress(items: &mut [Source]) -> bool {
    let Ok(looks) = LOOKS.lock() else {
        return true;
    };
    let mut known = true;
    for s in items.iter_mut() {
        let app = s.app.identity();
        if let Some((_, name, icon)) = looks.iter().find(|look| look.0 == app) {
            s.name.clone_from(name);
            if s.icon.is_none() {
                s.icon.clone_from(icon);
            }
        } else {
            known = false;
        }
    }
    known
}
/// `whole`: the reader is done, so an app still without an icon has none.
fn remember(items: &[Source], whole: bool) {
    let Ok(mut looks) = LOOKS.lock() else {
        return;
    };
    let mut done = std::collections::HashSet::new();
    for s in items.iter().filter(|s| whole || s.icon.is_some()) {
        let app = s.app.identity();
        // The reader names an app's first window; its others may still have the file's name.
        if !done.insert(app.clone()) {
            continue;
        }
        looks.retain(|look| look.0 != app);
        looks.push((app, s.name.clone(), s.icon.clone()));
    }
    let old = looks.len().saturating_sub(LIMIT);
    looks.drain(..old);
}
#[derive(Default)]
pub(super) enum Wait {
    #[default]
    None,
    /// A list with a new app, until its second one comes.
    Held(Instant, List),
    /// The moment is over, the second list is still to come.
    Late,
}
impl Wait {
    /// The list to show now.
    pub fn next(&mut self, list: Option<List>, now: Instant) -> Option<List> {
        let Some((mut items, strip)) = list else {
            if !matches!(self, Self::Held(end, _) if now >= *end) {
                return None;
            }
            let Self::Held(_, list) = std::mem::replace(self, Self::Late) else {
                return None;
            };
            return Some(list);
        };
        let whole = !matches!(self, Self::None);
        *self = Self::None;
        remember(&items, whole);
        if dress(&mut items) {
            return Some((items, strip));
        }
        *self = Self::Held(now + HOLD, (items, strip));
        None
    }
    pub fn left(&self) -> Option<Duration> {
        match self {
            Self::Held(end, _) => Some(end.saturating_duration_since(Instant::now())),
            _ => None,
        }
    }
}
/// The apps among `open` that have not been read.
fn unread(open: &[Identity]) -> bool {
    LOOKS.lock().is_ok_and(|looks| {
        !open
            .iter()
            .all(|app| looks.iter().any(|look| look.0 == *app))
    })
}
/// Kept, so a new app costs its own reading only: it remembers what it read.
type Reader = (sys::Worker, std::sync::mpsc::Receiver<()>);
static READER: Mutex<Option<Reader>> = Mutex::new(None);
/// The names and icons of what is open now: soon after the shell started, and when another
/// window came to the front (`crate::windows`). Reads nothing when every app is known.
pub(crate) fn prepare() {
    let Ok(_com) = glass_sys::status::Worker::new() else {
        return;
    };
    let Ok(groups) = glass_sys::desktop::dock::Tracker::default().snapshot() else {
        return;
    };
    let open: Vec<_> = groups.into_iter().map(|g| g.identity).collect();
    let Ok(mut reader) = READER.lock() else {
        return;
    };
    if !unread(&open) {
        return;
    }
    let (worker, news) = reader.get_or_insert_with(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = move || {
            let _ = tx.send(());
        };
        (sys::Worker::new(wake), rx)
    });
    worker.refresh();
    let mut wait = Wait::default();
    while unread(&open) && news.recv_timeout(Duration::from_secs(5)).is_ok() {
        // A list to show: the reader is done, also when an app in `open` is gone by now.
        if (worker.take()).is_some_and(|list| wait.next(Some(list), Instant::now()).is_some()) {
            break;
        }
    }
}
#[cfg(test)]
fn image(v: u8) -> Option<Image> {
    Some(Image {
        width: 1,
        height: 1,
        pixels: vec![v; 4].into(),
    })
}
#[test]
fn the_first_list_has_the_real_names_and_icons() {
    let old = LOOKS.lock().map(|mut l| std::mem::take(&mut *l)).ok();
    let now = Instant::now();
    let list = |n: usize, read: bool| {
        let mut items = fixtures(n);
        for (i, s) in items.iter_mut().enumerate() {
            s.app.aumid = Some(format!("Looks{i}!App"));
            (s.name, s.icon) = if read {
                (format!("Real {i}"), image(i as u8).filter(|_| i != 1))
            } else {
                (format!("raw{i}.exe"), None)
            };
        }
        (items, None)
    };
    let real = |shown: Option<List>| {
        let (items, _) = shown.expect("shown");
        (items.iter().enumerate())
            .all(|(i, s)| s.name == format!("Real {i}") && s.icon.is_some() == (i != 1))
    };
    let mut wait = Wait::default();
    // Never seen: the quick list waits, the whole one shows.
    assert!(wait.next(Some(list(3, false)), now).is_none() && wait.left().is_some());
    assert!(wait.next(None, now).is_none());
    assert!(real(wait.next(Some(list(3, true)), now)));
    // Seen: the quick list shows at once, also for the app that has no icon.
    assert!(real(wait.next(Some(list(3, false)), now)));
    assert!(wait.left().is_none());
    // A new app whose reading takes long: its letter shows, then its own look.
    assert!(wait.next(Some(list(4, false)), now).is_none());
    let (items, _) = wait.next(None, now + HOLD).expect("not kept back for good");
    assert_eq!(items[3].name, "raw3.exe");
    assert!(real(wait.next(Some(list(4, true)), now + HOLD)));
    if let (Some(old), Ok(mut looks)) = (old, LOOKS.lock()) {
        *looks = old;
    }
}
/// The reader's whole list names only the first window of an app: every one shows the real name,
/// now and the next time.
#[test]
fn each_window_of_an_app_has_its_real_name() {
    let mut items = fixtures(3);
    for s in &mut items {
        s.app.aumid = Some("LooksTwice!App".into());
        (s.name, s.icon) = ("twice".into(), image(1));
    }
    items[0].name = "Real Twice".into();
    let named = |items: &[Source]| items.iter().all(|s| s.name == "Real Twice");
    remember(&items, true);
    assert!(dress(&mut items) && named(&items));
    for s in &mut items {
        (s.name, s.icon) = ("twice".into(), None);
    }
    assert!(dress(&mut items) && named(&items));
    let app = items[0].app.identity();
    assert!(!unread(std::slice::from_ref(&app)));
    assert!(unread(&[
        app.clone(),
        Identity::App("looksnever!app".into())
    ]));
    if let Ok(mut looks) = LOOKS.lock() {
        looks.retain(|look| look.0 != app);
    }
}
/// Counts and times only.
#[test]
#[ignore = "Real open windows, reports counts and times only"]
fn local_first_lists() {
    let old = Instant::now();
    prepare();
    let first = old.elapsed();
    let known = LOOKS.lock().map_or(0, |l| l.len());
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = sys::Worker::new(move || {
        let _ = tx.send(());
    });
    let again = Instant::now();
    worker.refresh();
    rx.recv_timeout(Duration::from_secs(10)).expect("a list");
    let mut wait = Wait::default();
    let shown = wait.next(worker.take(), Instant::now()).is_some();
    eprintln!(
        "apps={known} reading_ms={} first_list_ms={} real_at_once={shown}",
        first.as_millis(),
        again.elapsed().as_millis()
    );
}
