//! "Name a batch": numbered copies under one typed name. The originals keep their names.
use super::{
    Tool, Why, out,
    serve::{Ctx, numbered},
    zip::read_failed,
};
use std::{
    ffi::{OsStr, OsString},
    fs::OpenOptions,
    io::{ErrorKind, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Storage::FileSystem::FILE_SHARE_READ, UI::Shell::StrCmpLogicalW},
    core::HSTRING,
};

/// One copy to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub from: PathBuf,
    stem: OsString,
    /// " 07": never cut away from a long name.
    number: String,
    ext: String,
}
impl Named {
    /// The name the copy gets, for the preview rows. Looks at the disk, so ask only for the rows
    /// that show. (The move that never replaces decides for real.)
    pub fn name(&self) -> OsString {
        let name = |n| out::candidate(&self.stem, &self.number, &self.ext, n);
        (1..=99)
            .map(name)
            .find(|name| self.from.with_file_name(name).symlink_metadata().is_err())
            .unwrap_or_else(|| name(1))
    }
}

/// The typed name without the spaces around it, if Windows allows it as a file name.
fn allowed(typed: &str) -> Option<&str> {
    let name = typed.trim();
    let device = |d: &str| {
        let d = d.trim_end().to_ascii_uppercase();
        matches!(d.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].iter().any(|p| {
                d.strip_prefix(p).is_some_and(|n| {
                    let mut n = n.chars();
                    matches!(n.next(), Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'))
                        && n.next().is_none()
                })
            })
    };
    let bad = name.is_empty()
        || name.ends_with('.')
        || name.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c))
        || device(name.split('.').next().unwrap_or(name));
    (!bad).then_some(name)
}
/// Which copies "Lab report" makes: "Lab report 01.jpg", ... in the natural order of the old names
/// (2 before 10), each with its own ending. Looks at nothing on the disk.
pub fn plan(files: &[PathBuf], typed: &str) -> Result<Vec<Named>, Why> {
    let stem = OsStr::new(allowed(typed).ok_or(Why::BadName)?);
    // By name alone: the files may come from several folders.
    let mut files: Vec<_> = files
        .iter()
        .map(|f| (HSTRING::from(f.file_name().unwrap_or_default()), f))
        .collect();
    // SAFETY: two terminated strings for the call.
    files.sort_by(|a, b| unsafe { StrCmpLogicalW(&a.0, &b.0) }.cmp(&0));
    let digits = files.len().to_string().len();
    let named = files.iter().enumerate().map(|(i, (_, f))| Named {
        from: f.to_path_buf(),
        stem: stem.to_owned(),
        number: format!(" {:0digits$}", i + 1),
        ext: f.extension().unwrap_or_default().to_string_lossy().into(),
    });
    Ok(named.collect())
}
/// How large the copies are together. Reads the disk: once per pick, not per key.
pub fn size(files: &[PathBuf]) -> u64 {
    files
        .iter()
        // Cloud-only files are left out.
        .filter(|f| out::online_only(f).is_ok_and(|online| !online))
        .map(|f| f.metadata().map_or(0, |m| m.len()))
        .sum()
}

static ASKED: Mutex<Option<(Instant, Asked)>> = Mutex::new(None);
const ASK_LIFE: Duration = Duration::from_secs(5);
/// A tool that needs a word or a yes first, and its files.
pub type Asked = (Tool, Vec<PathBuf>);
/// The owner picked such a tool: Spotlight, about to open, takes it with [`take`].
/// Kept in memory only.
pub fn ask(tool: Tool, files: Vec<PathBuf>) {
    *ASKED.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), (tool, files)));
}
/// What to ask for, once, and only just after [`ask`].
pub fn take() -> Option<Asked> {
    let asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner).take();
    asked.filter(|(at, _)| at.elapsed() < ASK_LIFE).map(|a| a.1)
}

pub(super) fn copies(ctx: &mut Ctx, files: &[PathBuf], typed: &str) -> Result<(), Why> {
    let plan = plan(files, typed)?;
    let files: Vec<PathBuf> = plan.iter().map(|n| n.from.clone()).collect();
    // shortcut: room is counted per folder, so two folders on one nearly full disk are only noticed
    // while writing; count per volume if that ever matters.
    let mut dirs: Vec<_> = files.iter().filter_map(|f| f.parent()).collect();
    dirs.sort();
    dirs.dedup();
    for dir in dirs {
        let here = files.iter().filter(|f| f.parent() == Some(dir)).cloned();
        out::room(dir, size(&here.collect::<Vec<_>>()))?;
    }
    let total = size(&files).max(1);
    let mut done = 0;
    let mut block = vec![0; 1 << 20];
    numbered(ctx, &files, |ctx, i, file| {
        copy(file, &plan[i], &mut block, |read| {
            done += read;
            // Bytes do not fit the pipe's numbers. 1000 is never a file count, so it shows as %.
            ctx.progress((done.min(total) as f64 / total as f64 * 1000.) as u32, 1000);
            ctx.check()
        })
    })
}
fn copy(
    file: &Path,
    to: &Named,
    block: &mut [u8],
    mut step: impl FnMut(u64) -> Result<(), Why>,
) -> Result<PathBuf, Why> {
    // Nobody may write the source meanwhile. The `\\?\` form is for long paths.
    let mut from = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(file.canonicalize().map_err(|e| read_failed(&e))?)
        .map_err(|e| read_failed(&e))?;
    let time = from.metadata().and_then(|m| m.modified());
    let dir = file.parent().ok_or(Why::CantSave)?;
    let mut temp = out::Temp::new(dir, out::zone(file))?;
    loop {
        let n = match from.read(block) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(Why::Unreadable),
        };
        temp.file()
            .write_all(&block[..n])
            .map_err(|e| out::failed(&e))?;
        step(n as u64)?;
    }
    if let Ok(time) = time {
        // Nice to have: a drive that refuses still gets the whole copy.
        let _ = temp.file().set_modified(time);
    }
    temp.publish(&to.stem, &to.number, &to.ext)
}

#[cfg(test)]
mod tests {
    use super::super::{
        out::tests::Dir,
        serve::{Reply, tests::local},
    };
    use super::*;
    use std::time::SystemTime;

    fn names(files: &[&str], typed: &str) -> Vec<String> {
        let files: Vec<PathBuf> = files
            .iter()
            .map(|f| Path::new(r"Z:\none").join(f))
            .collect();
        plan(&files, typed)
            .expect("plan")
            .iter()
            .map(|n| n.name().to_string_lossy().into_owned())
            .collect()
    }
    #[test]
    fn numbers_follow_the_natural_order_and_endings_stay() {
        assert_eq!(
            names(&["b 10.jpg", r"sub\b 2.PNG", "B 1.docx"], " Lab report "),
            ["Lab report 1.docx", "Lab report 2.PNG", "Lab report 3.jpg"]
        );
        let ten: Vec<String> = (0..10).map(|i| format!("{i}.txt")).collect();
        let ten: Vec<&str> = ten.iter().map(String::as_str).collect();
        let made = names(&ten, "\u{635}\u{648}\u{631}");
        assert_eq!(made[0], "\u{635}\u{648}\u{631} 01.txt");
        assert_eq!(made[9], "\u{635}\u{648}\u{631} 10.txt");
        assert_eq!(names(&["noending", "x"], "v1.2"), ["v1.2 1", "v1.2 2"]);
        let long = names(&["a.jpg", "b.jpg"], &"x".repeat(400));
        assert!(long[1].ends_with("x 2.jpg") && long[1].len() <= 255);
    }
    #[test]
    fn names_windows_refuses_are_refused() {
        for bad in [
            "", "  ", "a/b", r"a\b", "a:b", "a*", "a?", "\"a", "<a", "a>", "a|", "a\tb", "a.",
            "con", "NUL.x", "Com1", "lpt9 ", "..",
        ] {
            assert_eq!(plan(&["a".into()], bad), Err(Why::BadName), "{bad:?}");
        }
        for good in ["Console", "COM", "COM10", "a.b", "Dr. X", "\u{635}"] {
            assert!(plan(&["a".into()], good).is_ok(), "{good}");
        }
    }
    #[test]
    fn copies_are_whole_and_nothing_is_touched() {
        let d = Dir::new("names");
        let other = d.0.join("other");
        std::fs::create_dir(&other).expect("folder");
        let old = SystemTime::now() - Duration::from_secs(1_000_000);
        // Longer than one block.
        let big: Vec<u8> = (0..2_500_000u32).map(|n| (n ^ (n >> 9)) as u8).collect();
        let files = [
            d.0.join("p 10.bin"),
            other.join("p 2.txt"),
            d.0.join("gone.txt"),
        ];
        let mut mark = files[1].clone().into_os_string();
        mark.push(":Zone.Identifier");
        std::fs::write(&files[0], &big).expect("source");
        std::fs::write(&files[1], b"two").expect("source");
        std::fs::write(mark, b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://x\r\n").expect("mark");
        for path in &files[..2] {
            let f = OpenOptions::new().write(true).open(path).expect("open");
            f.set_modified(old).expect("time");
        }
        std::fs::write(d.0.join("Lab 3.bin"), b"mine").expect("taken");
        assert_eq!(size(&files), 2_500_003);
        let preview = plan(&files, "Lab").expect("plan");
        assert_eq!(preview[2].name(), "Lab 3 (2).bin");

        let (end, said) = local(false, |c| copies(c, &files, "Lab"));
        assert_eq!(end, Ok(()));
        let (steps, results): (Vec<_>, Vec<_>) = said
            .into_iter()
            .partition(|r| matches!(r, Reply::Progress(..)));
        assert!(
            steps
                .iter()
                .all(|r| matches!(r, Reply::Progress(n, 1000) if *n <= 1000))
        );
        let (two, ten) = (other.join("Lab 2.txt"), d.0.join("Lab 3 (2).bin"));
        // "gone" sorts first and keeps its number.
        assert_eq!(
            results,
            [
                Reply::Skip(Why::Gone),
                Reply::Made(two.clone()),
                Reply::Made(ten.clone())
            ]
        );
        assert!(std::fs::read(&ten).expect("copy") == big);
        assert_eq!(out::zone(&two), Some(3));
        for path in [&two, &ten, &files[0]] {
            let time = path.metadata().and_then(|m| m.modified()).expect("time");
            let off = time.duration_since(old).unwrap_or_else(|e| e.duration());
            assert!(off < Duration::from_secs(3), "{off:?}");
        }
        assert_eq!(std::fs::read(d.0.join("Lab 3.bin")).expect("old"), b"mine");
        assert_eq!(
            d.names(),
            ["Lab 3 (2).bin", "Lab 3.bin", "other", "p 10.bin"]
        );
    }
    #[test]
    fn cancel_leaves_no_half_copy() {
        let d = Dir::new("halfcopy");
        let file = d.0.join("a.bin");
        std::fs::write(&file, vec![1; 3 << 20]).expect("source");
        let to = plan(std::slice::from_ref(&file), "b")
            .expect("plan")
            .remove(0);
        let mut steps = 0;
        let end = copy(&file, &to, &mut vec![0; 1 << 20], |_| {
            steps += 1;
            if steps == 2 {
                Err(Why::Stopped)
            } else {
                Ok(())
            }
        });
        assert_eq!((end, steps), (Err(Why::Stopped), 2));
        assert_eq!(d.names(), ["a.bin"]);
    }
    #[test]
    fn a_file_in_use_says_so() {
        let d = Dir::new("inuse");
        let files = [d.0.join("a.txt"), d.0.join("b.txt")];
        for f in &files {
            std::fs::write(f, b"x").expect("source");
        }
        let writer = OpenOptions::new().append(true).open(&files[0]);
        let (end, said) = local(false, |c| copies(c, &files, "Lab"));
        drop(writer);
        assert_eq!(end, Ok(()));
        assert!(said.contains(&Reply::Skip(Why::Busy)));
        assert!(said.contains(&Reply::Made(d.0.join("Lab 2.txt"))));
    }
    #[test]
    fn asked_files_are_taken_once_and_not_late() {
        let job = || (Tool::Names, vec!["a".into()]);
        ask(job().0, job().1);
        assert_eq!(take(), Some(job()));
        assert_eq!(take(), None);
        let late = Instant::now().checked_sub(ASK_LIFE).expect("uptime");
        *ASKED.lock().expect("lock") = Some((late, job()));
        assert_eq!(take(), None);
    }
}
