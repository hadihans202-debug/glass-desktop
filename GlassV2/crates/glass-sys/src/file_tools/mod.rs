//! File tools: small jobs on the owner's files (smaller pictures, PDF, zip, ...).
//!
//! # The one contract (every action follows it)
//! - **Helper.** The shell calls [`start`]; it runs `GlassV2.exe --file-job` (= [`serve`]) in a
//!   kill-on-close job object, below normal priority, 1 GB at most (4 for video), never elevated. The request
//!   (tool, files, typed text) goes over stdin, never on the command line. One job at a time.
//!   A window that lets the owner pick something only RETURNS the choice; the shell starts the job.
//! - **Cancel.** stdin stays open. One byte (or a closed pipe) = stop; 5 s later it is killed.
//!   A game, or another full-screen app, stops a job the same way. After [`serve::Ctx::free`] (a
//!   visible Office window exists, or our file is open in the owner's PowerPoint) the helper is
//!   never killed; it may go on after the job's end to close that file.
//!   One helper besides the job exists: [`stills`], a look at the two ends of a clip before a trim.
//! - **Output.** Beside the original, never over anything: `stem + " (tag)" + " (n)"`
//!   ([`out::candidate`]), a move that never replaces. Originals are only read.
//! - **Temp.** [`out::Temp`] (our own handle, Windows deletes it if we die) wherever the writer can
//!   take a handle; [`out::PathTemp`] for writers that open by path and for folders: the shell is
//!   told the name first and removes it if the helper dies.
//! - **Internet mark.** Only the zone number is copied ([`out::zone`]); the stream also holds the
//!   download address. A mark that cannot be read counts as 3; one that cannot be written fails.
//! - **Cloud-only files** are never downloaded ([`out::online_only`], asked BEFORE opening).
//!   One-output-per-file jobs skip and say "N left out" ([`serve::each`]); a bundle (zip, PDF) is
//!   all or nothing.
//! - **Pictures** go through [`picture`] only: turned upright, sRGB, sized by AREA, no metadata.
//! - **Privacy.** Reasons and notes are fixed codes ([`Why`], [`Note`]); no name, path or Windows
//!   error text is ever logged. Paths travel only over the two pipes.
pub mod clips;
pub mod cover;
mod engine;
mod gif;
mod inflate;
mod job;
pub mod lift;
mod media;
pub mod names;
pub(crate) mod ocr;
mod office;
pub mod out;
mod pdf;
mod pdf_jobs;
pub mod picture;
pub mod serve;
pub mod sharpen;
mod sharpen_model;
pub mod subject;
mod subject_model;
mod unzip;
mod zip;

pub use job::{Stills, View, cancel, clear, set_wake, start, stills, view};
pub(crate) use ocr::PICTURE_TEXT;
pub use ocr::{Line, copy_words, lines};
pub use serve::serve;

use std::path::{Path, PathBuf};

/// At most this many files in one job.
pub const MAX_FILES: usize = 256;

/// Every picked action. Only [`Tool::built`] ones are ever offered or run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Under2Mb,
    Under500Kb,
    Jpg,
    Png,
    NoLocation,
    TurnLeft,
    TurnRight,
    PhotosPdf,
    Zip,
    PdfPictures,
    JoinPdf,
    SmallerPdf,
    SomePages,
    Unzip,
    Names,
    CopyText,
    SmallerVideo,
    Sound,
    OfficePdf,
    SearchPdf,
    Trim,
    Gif,
    /// Opens a window ([`cover`]); never a `--file-job` job.
    Cover,
    /// The helper behind Quick Look's hold ([`lift::file`]); no menu shows it.
    Lift,
    /// Opens a window ([`sharpen`]); never a `--file-job` job.
    Sharper,
}
impl Tool {
    /// Menu order. The place in this list is also the number on the pipe.
    pub const ALL: [Self; 25] = [
        Self::Under2Mb,
        Self::Under500Kb,
        Self::Jpg,
        Self::Png,
        Self::NoLocation,
        Self::TurnLeft,
        Self::TurnRight,
        Self::PhotosPdf,
        Self::Zip,
        Self::PdfPictures,
        Self::JoinPdf,
        Self::SmallerPdf,
        Self::SomePages,
        Self::Unzip,
        Self::Names,
        Self::CopyText,
        Self::SmallerVideo,
        Self::Sound,
        Self::OfficePdf,
        Self::SearchPdf,
        Self::Trim,
        Self::Gif,
        Self::Cover,
        Self::Lift,
        Self::Sharper,
    ];
    /// Grows as each action ships.
    pub fn built(self) -> bool {
        matches!(
            self,
            Self::Under2Mb
                | Self::Under500Kb
                | Self::Jpg
                | Self::Png
                | Self::NoLocation
                | Self::TurnLeft
                | Self::TurnRight
                | Self::Names
                | Self::CopyText
                | Self::Zip
                | Self::Unzip
                | Self::SmallerVideo
                | Self::Sound
                | Self::Trim
                | Self::Gif
                | Self::PhotosPdf
                | Self::PdfPictures
                | Self::JoinPdf
                | Self::SmallerPdf
                | Self::SomePages
                | Self::OfficePdf
                | Self::SearchPdf
                | Self::Cover
                | Self::Lift
                | Self::Sharper
        )
    }
    /// The menu row.
    pub fn label(self) -> &'static str {
        match self {
            Self::Under2Mb => "Smaller: under 2 MB",
            Self::Under500Kb => "Smaller: under 500 KB",
            Self::Jpg => "Convert to JPG",
            Self::Png => "Convert to PNG",
            Self::NoLocation => "Remove location",
            Self::TurnLeft => "Turn left",
            Self::TurnRight => "Turn right",
            Self::PhotosPdf => "Photos to one PDF",
            Self::Zip => "Zip (bundles, not smaller)",
            Self::PdfPictures => "PDF pages to pictures",
            Self::JoinPdf => "Join into one PDF",
            Self::SmallerPdf => "Make a scanned PDF smaller",
            Self::SomePages => "Save some pages as a new PDF",
            Self::Unzip => "Unzip to a new folder",
            Self::Names => "Name a batch",
            Self::CopyText => "Copy text from picture",
            Self::SmallerVideo => "Make video smaller",
            Self::Sound => "Sound only",
            Self::OfficePdf => "Save as PDF",
            Self::SearchPdf => "Searchable PDF",
            Self::Trim => "Trim a clip",
            Self::Gif => "Make a GIF (first 6 seconds)",
            Self::Cover => "Hide private parts",
            Self::Lift => "Lift the subject",
            Self::Sharper => "Make sharper",
        }
    }
    /// Rows under one heading in a menu, so one picture does not give nine rows; `None` = its own row.
    pub fn group(self) -> Option<&'static str> {
        match self {
            Self::Under2Mb | Self::Under500Kb => Some("Smaller"),
            Self::Jpg | Self::Png => Some("Convert"),
            Self::TurnLeft | Self::TurnRight => Some("Turn"),
            _ => None,
        }
    }
    /// What the island says while it runs.
    pub fn doing(self) -> &'static str {
        match self {
            Self::Under2Mb | Self::Under500Kb | Self::SmallerPdf => "Making smaller",
            Self::PhotosPdf
            | Self::JoinPdf
            | Self::SomePages
            | Self::OfficePdf
            | Self::SearchPdf => "Making PDF",
            Self::PdfPictures => "Saving pages",
            Self::SmallerVideo => "Making smaller",
            Self::Zip => "Zipping",
            Self::Unzip => "Unzipping",
            Self::Sound => "Saving the sound",
            Self::Trim => "Trimming",
            Self::Gif => "Making a GIF",
            Self::Jpg | Self::Png => "Converting",
            Self::NoLocation => "Removing location",
            Self::TurnLeft | Self::TurnRight => "Turning",
            Self::Names => "Making copies",
            Self::CopyText => "Reading text",
            _ => "Working",
        }
    }
    /// Shown with "Make it" and "Cancel" BEFORE [`start`]: what the result will lack.
    pub fn warning(self) -> Option<&'static str> {
        Some(match self {
            Self::JoinPdf => {
                "PDF pages become pictures. You will not be able to select or search their text. \
                 Links and forms stop working."
            }
            Self::SomePages => {
                "Pages become pictures. You will not be able to select or search their text. \
                 Links and forms stop working."
            }
            Self::SmallerPdf => {
                "For scanned pages. Pages become pictures: text can't be selected. A typed \
                 document often gets bigger; then nothing is saved."
            }
            Self::SearchPdf => {
                "Lets you search printed English and other Western-letter text. Handwriting and \
                 other alphabets are mostly missed. Some words will be read wrong, and you can't \
                 see which."
            }
            Self::Trim => "Saved as a new copy. The quality may drop a little.",
            _ => return None,
        })
    }
    /// The hint in the text box of a tool that needs [`start`]'s `typed`.
    pub fn asks(self) -> Option<&'static str> {
        match self {
            Self::SomePages => Some("Pages to save, like 2-5, 8"),
            Self::Trim => Some("Part to keep, like 0:12-0:47"),
            // Spotlight shows this one, with a preview: names::ask.
            Self::Names => Some("Name for the copies, like Lab report"),
            _ => None,
        }
    }
    /// Whether this typed text can work, before anything starts.
    pub fn understands(self, typed: &str) -> Result<(), Why> {
        match self {
            Self::SomePages => pdf_jobs::ranges(typed).map(drop).ok_or(Why::PageText),
            Self::Trim => media::times(typed).map(drop).ok_or(Why::Times),
            Self::Names => names::plan(&[], typed).map(drop),
            _ => Ok(()),
        }
    }
    /// No word from the helper for this long = stuck.
    fn stall(self) -> std::time::Duration {
        // Office gets 180 s of its own and sends no progress.
        std::time::Duration::from_secs(if self == Self::OfficePdf { 200 } else { 120 })
    }
    /// The helper gets no more than this. Video takes the most: measured 1 GB for 1080p and 3.1 GB
    /// for trimming 4K, all of it gone when the job ends.
    fn memory(self) -> usize {
        match self {
            Self::SmallerVideo | Self::Sound | Self::Trim | Self::Gif => 4 << 30,
            _ => 1 << 30,
        }
    }
    /// The rule for which files an action is offered on.
    pub fn fits(self, items: &[Item]) -> bool {
        use Kind::*;
        let all = |k: Kind| !items.is_empty() && items.iter().all(|i| i.kind == k);
        let one = |k: Kind| items.len() == 1 && all(k);
        match self {
            Self::Under2Mb
            | Self::Under500Kb
            | Self::NoLocation
            | Self::TurnLeft
            | Self::TurnRight
            | Self::PhotosPdf
            | Self::SearchPdf => all(Picture),
            Self::Jpg => all(Picture) && items.iter().any(|i| !i.jpg),
            Self::Png => all(Picture) && items.iter().any(|i| !i.png),
            Self::Zip => !items.is_empty() && !one(Zip),
            Self::Unzip => all(Zip),
            Self::OfficePdf => all(Office),
            Self::JoinPdf => {
                items.len() > 1
                    && items.iter().all(|i| matches!(i.kind, Pdf | Picture))
                    && items.iter().any(|i| i.kind == Pdf)
            }
            Self::CopyText => one(Picture),
            Self::Cover | Self::Lift | Self::Sharper => one(Picture) && !items[0].gif,
            Self::PdfPictures | Self::SomePages | Self::SmallerPdf => one(Pdf),
            Self::SmallerVideo | Self::Sound | Self::Trim | Self::Gif => one(Video),
            Self::Names => items.len() > 1 && items.iter().all(|i| i.kind != Folder),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Picture,
    Pdf,
    Office,
    Video,
    Zip,
    Other,
    Folder,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    jpg: bool,
    png: bool,
    gif: bool,
}
impl Item {
    /// From the name alone; `folder` comes from the caller's one look at the disk.
    pub fn new(path: &Path, folder: bool) -> Self {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let kind = match ext.as_str() {
            _ if folder => Kind::Folder,
            "jpg" | "jpeg" | "jfif" | "png" | "bmp" | "gif" | "tif" | "tiff" | "heic" | "heif"
            | "webp" => Kind::Picture,
            "pdf" => Kind::Pdf,
            "doc" | "docx" | "rtf" | "odt" | "ppt" | "pptx" | "odp" => Kind::Office,
            "mp4" | "mov" | "m4v" | "mkv" | "avi" | "wmv" | "webm" => Kind::Video,
            "zip" => Kind::Zip,
            _ => Kind::Other,
        };
        Self {
            kind,
            jpg: matches!(ext.as_str(), "jpg" | "jpeg" | "jfif"),
            png: ext == "png",
            gif: ext == "gif",
        }
    }
}

/// The switch in Settings (on unless the owner turned it off). Also gates "Hide private parts".
pub fn enabled() -> bool {
    on(&crate::settings_text())
}
fn on(settings: &str) -> bool {
    crate::quick::value(settings, "file_tools") != Some("0")
}
/// The rows every door shows for these files, in menu order; empty = show no row at all.
/// Reads the settings file and looks at each file once: call it when the files or the pick
/// change, never per frame or per progress step.
pub fn actions(files: &[PathBuf]) -> Vec<Tool> {
    if !enabled() {
        return Vec::new();
    }
    offered(files, office::usable)
}
/// `office`: the Office program for this file is on this PC.
fn offered(files: &[PathBuf], office: fn(&Path) -> bool) -> Vec<Tool> {
    if files.len() > MAX_FILES {
        return Vec::new();
    }
    // A file that is gone is left out.
    let items: Vec<Item> = files
        .iter()
        .filter_map(|p| Some(Item::new(p, p.symlink_metadata().ok()?.is_dir())))
        .collect();
    Tool::ALL
        .into_iter()
        .filter(|t| *t != Tool::Lift && t.built() && t.fits(&items))
        .filter(|t| *t != Tool::OfficePdf || files.iter().all(|f| office(f)))
        .collect()
}

/// One row of a door's File tools menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Tool(Tool),
    /// A heading: [`menu`] with it gives the rows under it.
    Group(&'static str),
}
impl Pick {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tool(tool) => tool.label(),
            Self::Group(name) => name,
        }
    }
}
/// The rows for what [`actions`] gave: tools that belong together stand behind one heading,
/// `open` is the heading that was picked.
pub fn menu(tools: &[Tool], open: Option<&str>) -> Vec<Pick> {
    let mut rows = Vec::new();
    for &tool in tools.iter().filter(|t| **t != Tool::Lift) {
        let group = tool.group();
        let alone = tools.iter().filter(|t| t.group() == group).count() == 1;
        let row = match (open, group) {
            (Some(open), Some(g)) if g == open => Pick::Tool(tool),
            (Some(_), _) => continue,
            (None, Some(g)) if !alone => Pick::Group(g),
            (None, _) => Pick::Tool(tool),
        };
        if !rows.contains(&row) {
            rows.push(row);
        }
    }
    rows
}
/// A tool was picked, for every door: starts it, or first opens Spotlight where it needs a
/// word or a yes.
pub fn choose(tool: Tool, files: Vec<PathBuf>) {
    if tool.asks().is_none() && tool.warning().is_none() {
        // Busy: the island already shows the job that runs.
        start(tool, files, "");
        return;
    }
    names::ask(tool, files);
    let _ = crate::preview::launch_surface("spotlight");
}

/// Windows' own name order (1, 2, 10) for files that arrive together. The order of the list given to
/// [`start`] is the page order, so sort each drop once, when it lands, and keep drops in order.
pub fn name_order(files: &mut [PathBuf]) {
    let text = |f: &PathBuf| windows::core::HSTRING::from(f.as_path());
    files.sort_by(|a, b| {
        // SAFETY: two terminated strings for the call.
        unsafe { windows::Win32::UI::Shell::StrCmpLogicalW(&text(a), &text(b)) }.cmp(&0)
    });
}

macro_rules! codes {
    ($(#[$doc:meta])* $name:ident { $($(#[$item:meta])* $code:ident => $line:literal,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($(#[$item])* $code,)* }
        impl $name {
            const ALL: &[Self] = &[$(Self::$code,)*];
            /// The plain words for the owner.
            pub fn line(self) -> &'static str {
                match self { $(Self::$code => $line,)* }
            }
            fn from_code(n: usize) -> Option<Self> {
                Self::ALL.get(n).copied()
            }
        }
    };
}
codes! {
    /// Why a file was left out or a job ended. The number goes over the pipe, the words stay here.
    Why {
        Stopped => "Stopped",
        Game => "Stopped for your game",
        FullScreen => "Stopped: a full-screen app is open",
        Stuck => "Stopped: no answer for too long",
        Broken => "Couldn't finish",
        Off => "File tools are turned off",
        Elevated => "File tools don't run as administrator",
        TooMany => "Too many files at once",
        Gone => "The file is gone",
        Online => "Only in the cloud, not on this PC",
        Unreadable => "Couldn't read this file",
        NeedsHeif => "Windows needs the HEIF and HEVC add-ons to open this photo",
        NeedsAv1 => "Windows needs the AV1 add-on to open this picture",
        NeedsWebp => "Windows needs the WebP add-on to open this picture",
        SeveralPages => "Has several pages or moves, left as it is",
        TooLarge => "This picture is too large",
        TooLong => "Too long to shrink and stay readable",
        Already2Mb => "Already under 2 MB",
        Already500Kb => "Already under 500 KB",
        Not2Mb => "Couldn't get it under 2 MB",
        Not500Kb => "Couldn't get it under 500 KB",
        CantSave => "Can't save in that folder",
        DiskFull => "The disk is full",
        NoMark => "This drive can't keep the download warning",
        Details => "Couldn't remove the hidden photo details",
        IsJpg => "Already a JPG",
        IsPng => "Already a PNG",
        BadName => "That name can't be used",
        LongText => "This picture is too long to read",
        NoWords => "No text found",
        NoCopy => "Couldn't copy, try again",
        PdfClosed => "Can't open this PDF. It may have a password",
        ManyPages => "More than 500 pages, too many at once",
        PageText => "Type the pages like this: 2-5, 8",
        NoSuchPage => "This PDF doesn't have all of those pages",
        AlreadySmall => "Already small",
        NoReader => "Windows has no text reader installed",
        // Zip, unzip and video.
        Link => "Links to other places are left out",
        Busy => "A file is open in another app",
        Nothing => "Nothing in there to zip",
        Name => "Has names Windows can't hold",
        Password => "This zip has a password",
        Packing => "Uses a packing Glass can't open",
        Unsafe => "This zip looks unsafe",
        Damaged => "This zip is damaged",
        EmptyZip => "This zip is empty",
        NoVideo => "Windows can't read this video",
        NoSound => "This video has no sound",
        Heavy => "This video needs too much memory",
        LongPath => "The folder path is too long",
        Place => "Couldn't remove the location",
        Times => "Needs a start and an end, like 0:12-0:47",
        // Word and PowerPoint.
        NoOffice => "Needs Word or PowerPoint on this PC",
        Locked => "Can't open this file. It may have a password",
        OfficeBusy => "Word or PowerPoint is busy, try again",
        OfficeOpen => "Open in PowerPoint, close it there first",
        OfficeInUse => "Stopped: you opened a file in Word or PowerPoint",
        OfficeStuck => "Couldn't finish. Open Word or PowerPoint once and look for a message",
        NoPdf => "Couldn't make a PDF from this file",
        OfficeLong => "Still working in PowerPoint, try again later",
        OfficeDialog => "PowerPoint is busy with a dialog",
        Working => "Another file job is running",
    }
}
impl Why {
    /// The rest of the files would end the same way, so the whole job ends.
    fn ends_all(self) -> bool {
        matches!(
            self,
            Self::Stopped | Self::DiskFull | Self::OfficeInUse | Self::OfficeStuck
        )
    }
}
codes! {
    /// Something true about a finished file that the done line must say.
    Note {
        White => "see-through parts became white",
        At12Mp => "saved at 12 megapixels",
        NoDetails => "no location, date or camera details",
        FirstOnly => "only the first picture of a moving one",
        NoText => "no text found",
        PageUnread => "one page was too long to read",
        OneTrack => "only one sound track is kept",
        Colours => "colours may change",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn items(names: &[&str]) -> Vec<Item> {
        names
            .iter()
            .map(|n| Item::new(Path::new(n), n.ends_with('/')))
            .collect()
    }
    #[test]
    fn each_tool_fits_its_files_and_no_others() {
        use Tool::*;
        // (tool, fits, does not fit)
        let table: [(Tool, &[&str], &[&str]); 25] = [
            (Under2Mb, &["a.JPG", "b.heic"], &["a.jpg", "b.pdf"]),
            (Under500Kb, &["a.webp"], &["a.jpg/"]),
            (Jpg, &["a.jpg", "b.png"], &["a.jpg", "b.JPEG"]),
            (Png, &["a.jpg"], &["a.PNG"]),
            (NoLocation, &["a.tiff"], &["a.mp4"]),
            (TurnLeft, &["a.bmp"], &[]),
            (TurnRight, &["a.gif"], &["a.txt"]),
            (PhotosPdf, &["a.jpg"], &["a.jpg", "b.docx"]),
            (Zip, &["a.txt", "dir/"], &["a.zip"]),
            (PdfPictures, &["a.pdf"], &["a.pdf", "b.pdf"]),
            (JoinPdf, &["a.pdf", "b.jpg"], &["a.jpg", "b.jpg"]),
            (SmallerPdf, &["a.pdf"], &["a.jpg"]),
            (SomePages, &["a.PDF"], &["a.docx"]),
            (Unzip, &["a.zip", "b.zip"], &["a.zip", "b.txt"]),
            (Names, &["a.txt", "b.zip"], &["a.txt", "dir/"]),
            (CopyText, &["a.png"], &["a.png", "b.png"]),
            (SmallerVideo, &["a.mov"], &["a.mov", "b.mov"]),
            (Sound, &["a.mkv"], &["a.mp3"]),
            (OfficePdf, &["a.docx", "b.ppt", "c.odp"], &["a.docm"]),
            (SearchPdf, &["a.jpg", "b.jpg"], &["a.pdf"]),
            (Trim, &["a.mp4"], &["a.gif"]),
            (Gif, &["a.webm"], &[]),
            (Cover, &["a.png"], &["a.gif"]),
            (Lift, &["a.jpg"], &["a.gif"]),
            (Sharper, &["a.heic"], &["a.jpg", "b.jpg"]),
        ];
        for ((tool, yes, no), listed) in table.into_iter().zip(Tool::ALL) {
            assert_eq!(tool, listed, "one row per tool, in order");
            assert!(tool.fits(&items(yes)), "{tool:?}");
            assert!(!tool.fits(&items(no)), "{tool:?}");
        }
    }
    #[test]
    fn only_built_tools_on_files_that_exist() {
        let dir = out::tests::Dir::new("offered");
        let (photo, gone) = (dir.0.join("a.png"), dir.0.join("gone.pdf"));
        std::fs::write(&photo, b"x").expect("file");
        let list = offered(&[photo.clone(), gone.clone()], |_| true);
        use Tool::*;
        let first = [Under2Mb, Under500Kb, Jpg, NoLocation, TurnLeft, TurnRight];
        assert!(list.starts_with(&first) && list.contains(&CopyText));
        assert!(list.iter().all(|t| t.built()) && !list.contains(&Tool::JoinPdf));
        // Lift is a hold in Quick Look, never a row.
        assert!(list.contains(&Sharper) && !list.contains(&Lift));
        assert!(!menu(&Tool::ALL, None).contains(&Pick::Tool(Lift)));
        assert!(offered(&[gone], |_| true).is_empty());
        assert!(offered(&vec![photo; MAX_FILES + 1], |_| true).is_empty());
    }
    #[test]
    fn office_files_need_their_office_program() {
        let dir = out::tests::Dir::new("office-offer");
        let files = ["a.docx", "b.pptx"].map(|n| dir.0.join(n));
        for f in &files {
            std::fs::write(f, b"x").expect("file");
        }
        let has = |office| offered(&files, office).contains(&Tool::OfficePdf);
        assert!(has(|_| true));
        assert!(!has(|_| false));
        assert!(!has(|f| f.ends_with("a.docx")), "Word alone");
    }
    #[test]
    fn tools_that_belong_together_stand_behind_one_heading() {
        use Tool::*;
        let photo = [Under2Mb, Under500Kb, Png, NoLocation, TurnLeft, TurnRight];
        let names = |open| -> Vec<_> { menu(&photo, open).iter().map(|p| p.label()).collect() };
        // One of a pair needs no heading.
        assert_eq!(
            names(None),
            ["Smaller", "Convert to PNG", "Remove location", "Turn"]
        );
        assert_eq!(names(Some("Turn")), ["Turn left", "Turn right"]);
        assert_eq!(menu(&photo, Some("Turn"))[1], Pick::Tool(TurnRight));
        assert!(menu(&[], None).is_empty());
        let heads: Vec<_> = menu(&Tool::ALL, None)
            .into_iter()
            .filter(|p| matches!(p, Pick::Group(_)))
            .collect();
        assert_eq!(heads.len(), 3);
    }
    #[test]
    fn typed_text_is_judged_before_a_job_starts() {
        use Tool::*;
        for (tool, good, bad, why) in [
            (SomePages, "2-5, 8", "all", Why::PageText),
            (Trim, "0:12-0:47", "0:12", Why::Times),
            (Names, "Lab report", "a/b", Why::BadName),
        ] {
            assert_eq!(tool.understands(good), Ok(()));
            assert_eq!(tool.understands(bad), Err(why));
            assert_eq!(tool.understands(""), Err(why));
        }
        assert_eq!(JoinPdf.understands(""), Ok(()));
    }
    #[test]
    fn pages_sort_like_explorer() {
        let mut files: Vec<PathBuf> = ["scan 10.jpg", "scan 2.jpg", "Scan 1.jpg"]
            .map(|n| Path::new(r"C:\a").join(n))
            .into();
        name_order(&mut files);
        let names: Vec<_> = files.iter().filter_map(|f| f.file_name()).collect();
        assert_eq!(names, ["Scan 1.jpg", "scan 2.jpg", "scan 10.jpg"]);
    }
    #[test]
    fn the_switch_is_on_until_turned_off() {
        assert!(on("") && on("file_tools=1\r\n"));
        assert!(!on("\u{feff}a=1\r\nFile_Tools = 0\r\n"));
    }
    #[test]
    fn codes_survive_the_pipe() {
        for (i, w) in Why::ALL.iter().enumerate() {
            assert_eq!((*w as usize, Why::from_code(i)), (i, Some(*w)));
        }
        for (i, n) in Note::ALL.iter().enumerate() {
            assert_eq!((*n as usize, Note::from_code(i)), (i, Some(*n)));
        }
        for (i, t) in Tool::ALL.iter().enumerate() {
            assert_eq!(*t as usize, i);
        }
    }
}
