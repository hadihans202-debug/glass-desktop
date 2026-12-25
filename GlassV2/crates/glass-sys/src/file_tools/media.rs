//! Video jobs with what Windows itself has: smaller, sound only, trim, a short GIF. Always the
//! software encoder: Windows does not say which chip the hardware one would wake.
use super::{
    Note, Tool, Why, gif, out,
    serve::{Ctx, STILL, each},
    zip::part,
};
use crate::{controls::within, pilot_data::Image};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows::{
    Foundation::TimeSpan,
    Media::{Editing::MediaClip, MediaProperties::*, Transcoding::MediaTranscoder},
    Storage::StorageFile,
    Win32::{
        Foundation::{E_OUTOFMEMORY, ERROR_DISK_FULL},
        System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
    },
    core::{GUID, HSTRING, Interface},
};

pub(super) const WAIT: Duration = Duration::from_secs(60);
/// "Smaller" means this many lines at most, and this many bits a second (more when it is fluid).
const LINES: u32 = 720;
const BITS: u32 = 2_500_000;
const BITS_FLUID: u32 = 4_000_000;
/// Sound in every result.
const SOUND_BITS: u32 = 192_000;
/// How bright values are stored; 15 and 16 are the two HDR ways.
const TRANSFER: GUID = GUID::from_u128(0x5fb0fce9_be5c_4935_a811_ec838f8eed93);

pub(super) fn run(ctx: &mut Ctx, tool: Tool, files: &[PathBuf], typed: &str) -> Result<(), Why> {
    // SAFETY: a flag on this thread, gone with the helper: the PC does not doze off meanwhile.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
    each(ctx, files, |ctx, path| match tool {
        Tool::SmallerVideo => smaller(ctx, path),
        Tool::Sound => sound(ctx, path),
        Tool::Trim => trim(ctx, path, typed),
        _ => gif::gif(ctx, path),
    })
}

pub(super) fn span(seconds: f64) -> TimeSpan {
    TimeSpan {
        Duration: (seconds * 1e7) as i64,
    }
}
pub(super) fn unread(e: &windows::core::Error) -> Why {
    match e.code() {
        c if c == ERROR_DISK_FULL.to_hresult() => Why::DiskFull,
        E_OUTOFMEMORY => Why::Heavy,
        _ => Why::NoVideo,
    }
}
/// Windows' media parts take no `\\?\` form, so a very long path cannot be used.
fn stored(path: &Path) -> Result<StorageFile, Why> {
    if path.as_os_str().encode_wide().count() >= 260 {
        return Err(Why::LongPath);
    }
    StorageFile::GetFileFromPathAsync(&HSTRING::from(path))
        .and_then(|op| within(op, WAIT))
        .map_err(|e| unread(&e))
}

/// What the owner's video is.
pub(super) struct Video {
    pub file: StorageFile,
    /// As stored; a phone's upright clip says so in `turned`.
    pub size: (u32, u32),
    pub turned: bool,
    /// Seconds.
    pub length: f64,
    rate: (u32, u32),
    bits: u32,
    sound: bool,
    hdr: bool,
    bytes: u64,
}
pub(super) fn look(path: &Path) -> Result<Video, Why> {
    let bytes = path.metadata().map_err(|_| Why::Gone)?.len();
    let file = stored(path)?;
    let read = || -> windows::core::Result<Option<Video>> {
        let profile = within(MediaEncodingProfile::CreateFromFileAsync(&file)?, WAIT)?;
        let facts = within(file.Properties()?.GetVideoPropertiesAsync()?, WAIT)?;
        // A file with sound only has no video here.
        let Ok(v) = profile.Video() else {
            return Ok(None);
        };
        let length = facts.Duration()?.Duration as f64 / 1e7;
        let mut bits = v.Bitrate()?;
        if bits == 0 && length > 0. {
            bits = (bytes as f64 * 8. / length) as u32;
        }
        let rate = v.FrameRate()?;
        let transfer = v.Properties()?.Lookup(TRANSFER).ok();
        let transfer = transfer
            .and_then(|t| t.cast::<windows::Foundation::IPropertyValue>().ok())
            .and_then(|t| t.GetUInt32().ok());
        Ok(Some(Video {
            size: (v.Width()?, v.Height()?),
            turned: matches!(facts.Orientation()?.0, 90 | 270),
            length,
            rate: (rate.Numerator()?, rate.Denominator()?),
            bits,
            sound: profile.Audio().is_ok_and(|a| a.SampleRate().is_ok()),
            hdr: matches!(transfer, Some(15 | 16)),
            bytes,
            file: file.clone(),
        }))
    };
    match read() {
        Ok(Some(v)) if v.size.0 > 0 && v.size.1 > 0 && v.length > 0. => Ok(v),
        Ok(_) => Err(Why::NoVideo),
        Err(e) => Err(unread(&e)),
    }
}
/// More than one sound track (game and microphone): only one can be kept. Not knowing is no error.
fn several_tracks(file: &StorageFile) -> bool {
    MediaClip::CreateFromFileAsync(file)
        .and_then(|op| within(op, WAIT))
        .and_then(|c| c.EmbeddedAudioTracks()?.Size())
        .is_ok_and(|n| n > 1)
}

/// Width, height and bits a second for "smaller"; `None` = it is small already.
fn target(size: (u32, u32), rate: (u32, u32), bits: u32) -> Option<(u32, u32, u32)> {
    let fluid = rate.0 > rate.1.saturating_mul(40);
    let most = if fluid { BITS_FLUID } else { BITS };
    let short = size.0.min(size.1);
    if short <= LINES && u64::from(bits) <= u64::from(most) * 11 / 10 {
        return None;
    }
    let to = |v: u32| {
        let v = u64::from(v) * u64::from(short.min(LINES)) / u64::from(short.max(1));
        even(v as u32)
    };
    Some((to(size.0), to(size.1), (bits / 2).clamp(100_000, most)))
}
/// The encoder takes even sizes only.
fn even(v: u32) -> u32 {
    (v & !1).max(2)
}
fn mp4(v: &Video, (w, h, bits): (u32, u32, u32)) -> windows::core::Result<MediaEncodingProfile> {
    let p = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD720p)?;
    let to = p.Video()?;
    to.SetWidth(w)?;
    to.SetHeight(h)?;
    to.SetBitrate(bits)?;
    if v.rate.0 > 0 && v.rate.1 > 0 {
        to.FrameRate()?.SetNumerator(v.rate.0)?;
        to.FrameRate()?.SetDenominator(v.rate.1)?;
    }
    if v.sound {
        p.SetAudio(&AudioEncodingProperties::CreateAac(48_000, 2, SOUND_BITS)?)?;
    } else {
        p.SetAudio(None)?;
    }
    Ok(p)
}

fn smaller(ctx: &mut Ctx, path: &Path) -> Result<PathBuf, Why> {
    let v = look(path)?;
    let to = target(v.size, v.rate, v.bits).ok_or(Why::AlreadySmall)?;
    let profile = mp4(&v, to).map_err(|e| unread(&e))?;
    let bits = to.2 + SOUND_BITS;
    let temp = make(ctx, path, &v, "mp4", &profile, bits, None)?;
    let new = temp.path().metadata().map_err(|_| Why::Broken)?.len();
    if new > v.bytes / 10 * 9 {
        return Err(Why::AlreadySmall);
    }
    let made = finish(ctx, path, &v, temp, " (smaller)", "mp4")?;
    ctx.sizes(v.bytes, new);
    Ok(made)
}
fn sound(ctx: &mut Ctx, path: &Path) -> Result<PathBuf, Why> {
    let v = look(path)?;
    if !v.sound {
        return Err(Why::NoSound);
    }
    let profile = MediaEncodingProfile::CreateM4a(AudioEncodingQuality::High);
    let profile = profile.map_err(|e| unread(&e))?;
    let temp = make(ctx, path, &v, "m4a", &profile, SOUND_BITS, None)?;
    finish(ctx, path, &v, temp, " (sound)", "m4a")
}
fn trim(ctx: &mut Ctx, path: &Path, typed: &str) -> Result<PathBuf, Why> {
    let times = times(typed).ok_or(Why::Times)?;
    let v = look(path)?;
    let (from, to) = (times.0, times.1.min(v.length));
    if to - from < 1. {
        return Err(Why::Times);
    }
    // As good as it was; a new copy all the same.
    let bits = v.bits.clamp(1_000_000, 40_000_000);
    let profile = mp4(&v, (even(v.size.0), even(v.size.1), bits)).map_err(|e| unread(&e))?;
    let cut = Some((from, to));
    let temp = make(ctx, path, &v, "mp4", &profile, bits + SOUND_BITS, cut)?;
    finish(ctx, path, &v, temp, " (trimmed)", "mp4")
}
/// The first and the last picture of the part that would be kept (nothing typed: of the whole clip).
pub(super) fn stills(ctx: &mut Ctx, path: &Path, typed: &str) -> Result<(), Why> {
    if out::online_only(path).map_err(|_| Why::Gone)? {
        return Err(Why::Online);
    }
    let v = look(path)?;
    let (from, to) = if typed.trim().is_empty() {
        (0., v.length)
    } else {
        times(typed).ok_or(Why::Times)?
    };
    let to = to.min(v.length);
    if to <= from {
        return Err(Why::Times);
    }
    let frames = gif::Frames::open(&v, STILL).map_err(|e| unread(&e))?;
    // At the end itself there is no picture any more.
    for (end, shown, at) in [(0, from, from), (1, to, (to - 0.05).max(from))] {
        ctx.check()?;
        for s in frames.at(&[at]).map_err(|e| unread(&e))? {
            let picture = Image {
                width: s.width,
                height: s.height,
                pixels: s.pixels.into(),
            };
            ctx.still(end, (shown * 1000.) as u32, picture);
        }
    }
    Ok(())
}
/// "0:12-0:47", "12 - 47.5", "1:02:03–1:02:10" in seconds, at least one apart.
pub(super) fn times(typed: &str) -> Option<(f64, f64)> {
    let one = |t: &str| -> Option<f64> {
        let parts: Vec<&str> = t.trim().split(':').collect();
        if parts.len() > 3 {
            return None;
        }
        let (last, first) = parts.split_last()?;
        let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        let mut all = 0.;
        for p in first {
            all = (all + f64::from(p.parse::<u16>().ok()?)) * 60.;
        }
        let last = plain(last).then(|| last.parse::<f64>().ok())??;
        (first.is_empty() || last < 60.).then_some(all + last)
    };
    let (a, b) = typed.split_once(['-', '\u{2013}'])?;
    let (a, b) = (one(a)?, one(b)?);
    (b - a >= 1.).then_some((a, b))
}

fn make(
    ctx: &mut Ctx,
    path: &Path,
    v: &Video,
    ext: &str,
    profile: &MediaEncodingProfile,
    bits: u32,
    cut: Option<(f64, f64)>,
) -> Result<out::PathTemp, Why> {
    let dir = path.parent().ok_or(Why::CantSave)?;
    let length = cut.map_or(v.length, |(a, b)| b - a);
    // The encoder may miss its goal; leave some room on the disk too.
    let bytes = f64::from(bits) / 8. * length * 1.5;
    out::room(dir, bytes as u64 + (64 << 20))?;
    let temp = out::PathTemp::new(dir, ext, out::zone(path), |p| ctx.temp(p))?;
    transcode(ctx, &v.file, &stored(&temp.path())?, profile, cut)?;
    Ok(temp)
}
fn finish(
    ctx: &mut Ctx,
    path: &Path,
    v: &Video,
    temp: out::PathTemp,
    keep: &str,
    ext: &str,
) -> Result<PathBuf, Why> {
    parts(&temp.path(), |all| {
        blank(all).map(|()| true).ok_or(Why::Place)
    })?;
    if tells_place(&temp.path())? {
        return Err(Why::Place);
    }
    let many = v.sound && several_tracks(&v.file);
    let made = temp.publish(path.file_stem().ok_or(Why::CantSave)?, keep, ext)?;
    if many {
        ctx.note(Note::OneTrack);
    }
    if v.hdr && ext == "mp4" {
        ctx.note(Note::Colours);
    }
    Ok(made)
}
fn transcode(
    ctx: &mut Ctx,
    from: &StorageFile,
    to: &StorageFile,
    profile: &MediaEncodingProfile,
    cut: Option<(f64, f64)>,
) -> Result<(), Why> {
    let start = || {
        let coder = MediaTranscoder::new()?;
        coder.SetHardwareAccelerationEnabled(false)?;
        coder.SetAlwaysReencode(true)?;
        if let Some((from, to)) = cut {
            coder.SetTrimStartTime(span(from))?;
            coder.SetTrimStopTime(span(to))?;
        }
        let ready = within(coder.PrepareFileTranscodeAsync(from, to, profile)?, WAIT)?;
        ready
            .CanTranscode()?
            .then(|| ready.TranscodeAsync())
            .transpose()
    };
    let work = start().map_err(|e| unread(&e))?.ok_or(Why::NoVideo)?;
    let share = Arc::new(AtomicU64::new(0));
    let (tx, rx) = mpsc::channel();
    let seen = share.clone();
    let ends = work
        .SetProgress(&windows_future::AsyncActionProgressHandler::new(
            move |_, percent: windows::core::Ref<f64>| {
                seen.store(((*percent).clamp(0., 100.) * 10.) as u64, Ordering::Relaxed);
                Ok(())
            },
        ))
        .and_then(|()| {
            work.when(move |_| {
                let _ = tx.send(());
            })
        });
    let mut told = u64::MAX;
    if ends.is_ok() {
        while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_millis(250))
        {
            if ctx.check().is_err() {
                // The file stays open until Windows has really stopped.
                let _ = work.Cancel();
                let _ = rx.recv_timeout(Duration::from_secs(4));
                return Err(Why::Stopped);
            }
            // Only news counts as a sign of life: the shell ends a job that says nothing.
            let now = share.load(Ordering::Relaxed);
            if now != told {
                told = now;
                part(ctx, now, 1000);
            }
        }
    }
    ends.and_then(|()| work.GetResults())
        .map_err(|e| unread(&e))
}

/// Goes over everything in an MP4 but the picture and sound data. `each` gets a whole part and says
/// if it changed it. A file that cannot be followed is an error, so nothing slips by.
fn parts(path: &Path, mut each: impl FnMut(&mut [u8]) -> Result<bool, Why>) -> Result<(), Why> {
    let bad = |_| Why::Place;
    let mut file = File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(bad)?;
    let len = file.metadata().map_err(bad)?.len();
    let (mut at, mut moov) = (0u64, false);
    while at < len {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at)).map_err(bad)?;
        file.read_exact(&mut head[..8]).map_err(bad)?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        if size == 1 {
            file.read_exact(&mut head[8..]).map_err(bad)?;
            size = u64::from_be_bytes(std::array::from_fn(|i| head[8 + i]));
        } else if size == 0 {
            size = len - at;
        }
        if size < 8 || size > len - at {
            return Err(Why::Place);
        }
        moov |= &head[4..8] == b"moov";
        if &head[4..8] != b"mdat" {
            if size > 64 << 20 {
                return Err(Why::Place);
            }
            let mut all = vec![0; size as usize];
            file.seek(SeekFrom::Start(at)).map_err(bad)?;
            file.read_exact(&mut all).map_err(bad)?;
            if each(&mut all)? {
                file.seek(SeekFrom::Start(at)).map_err(bad)?;
                file.write_all(&all).map_err(bad)?;
            }
        }
        at += size;
    }
    if moov { Ok(()) } else { Err(Why::Place) }
}
/// Windows carries the hidden details over, the place among them (seen on this PC). They become
/// empty space of the same size, so nothing else in the file moves.
fn blank(mut left: &mut [u8]) -> Option<()> {
    while !left.is_empty() {
        let size = u32::from_be_bytes(*left.first_chunk()?) as usize;
        let (part, rest) = left.split_at_mut_checked(size)?;
        left = rest;
        let (head, body) = part.split_at_mut_checked(8)?;
        match &head[4..] {
            b"moov" | b"trak" => blank(body)?,
            b"udta" | b"meta" | b"uuid" => {
                head[4..].copy_from_slice(b"free");
                body.fill(0);
            }
            _ => {}
        }
    }
    Some(())
}
/// Does the file still say where it was filmed?
fn tells_place(path: &Path) -> Result<bool, Why> {
    const PLACES: [&[u8]; 6] = [
        b"\xa9xyz",
        b"com.apple.quicktime.location",
        b"loci",
        b"mebx",
        b"gpmd",
        b"camm",
    ];
    let mut told = false;
    parts(path, |all| {
        told |= PLACES.iter().any(|p| all.windows(p.len()).any(|w| w == *p));
        Ok(false)
    })?;
    Ok(told)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{
        out::tests::Dir,
        serve::{Reply, tests::local},
        zip::tests::made,
    };
    use super::*;

    /// A 3 s, 10 pictures a second clip: noisy (so it is large), red first, blue from 1.5 s on, the
    /// top quarter always white; with a tone if asked. Plain AVI, written by hand.
    fn avi(w: u32, h: u32, sound: bool) -> Vec<u8> {
        fn part(id: &[u8], body: &[u8]) -> Vec<u8> {
            let mut p = id.to_vec();
            p.extend((body.len() as u32).to_le_bytes());
            p.extend(body);
            if body.len() % 2 == 1 {
                p.push(0);
            }
            p
        }
        fn list(id: &[u8], parts: &[Vec<u8>]) -> Vec<u8> {
            part(b"LIST", &[id.to_vec(), parts.concat()].concat())
        }
        fn nums(v: &[u32]) -> Vec<u8> {
            v.iter().flat_map(|n| n.to_le_bytes()).collect()
        }
        let (frames, frame) = (30, w * h * 3);
        let streams = 1 + u32::from(sound);
        let head = nums(&[
            100_000, 0, 0, 0x10, frames, 0, streams, frame, w, h, 0, 0, 0, 0,
        ]);
        let mut video = b"vidsDIB ".to_vec();
        video.extend(nums(&[0, 0, 0, 1, 10, 0, frames, frame, u32::MAX, 0, 0, 0]));
        let format = nums(&[40, w, h, 1 | 24 << 16, 0, frame, 0, 0, 0, 0]);
        let mut head = vec![
            part(b"avih", &head),
            list(b"strl", &[part(b"strh", &video), part(b"strf", &format)]),
        ];
        if sound {
            let mut audio = b"auds\0\0\0\0".to_vec();
            audio.extend(nums(&[
                0,
                0,
                0,
                1,
                48_000,
                0,
                frames * 4800,
                9600,
                u32::MAX,
                2,
                0,
                0,
            ]));
            // PCM, one channel, 16 bits.
            let format = nums(&[1 | 1 << 16, 48_000, 96_000, 2 | 16 << 16]);
            head.push(list(
                b"strl",
                &[part(b"strh", &audio), part(b"strf", &format)],
            ));
        }
        let (mut movi, mut seed) = (Vec::new(), 1u32);
        for f in 0..frames {
            let mut pixels = Vec::with_capacity(frame as usize);
            // Bottom row first, blue green red.
            for y in 0..h {
                for _ in 0..w {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let n = (seed >> 25) as u8;
                    pixels.extend(match (y >= h * 3 / 4, f < 15) {
                        (true, _) => [255; 3],
                        (_, true) => [n / 2, n / 2, 128 + n],
                        (_, false) => [128 + n, n / 2, n / 2],
                    });
                }
            }
            movi.push(part(b"00db", &pixels));
            if sound {
                let tone = |i: u32| {
                    if (i / 50).is_multiple_of(2) {
                        6000i16
                    } else {
                        -6000
                    }
                };
                let bytes: Vec<u8> = (0..4800).flat_map(|i| tone(i).to_le_bytes()).collect();
                movi.push(part(b"01wb", &bytes));
            }
        }
        let body = [b"AVI ".to_vec(), list(b"hdrl", &head), list(b"movi", &movi)];
        part(b"RIFF", &body.concat())
    }
    /// The clip as an MP4 of 12 Mbit/s at most.
    pub fn clip(d: &Dir, name: &str, (w, h): (u32, u32), sound: bool) -> PathBuf {
        // Pages first: AMD's driver fails the whole process at its end when a page is drawn after
        // a video was made. Only the tests do both; a helper does one job and ends.
        static PAGES: std::sync::Once = std::sync::Once::new();
        PAGES.call_once(super::super::pdf_jobs::tests::draw_one);
        let raw = d.0.join("raw.avi");
        std::fs::write(&raw, avi(w, h, sound)).expect("avi");
        let v = look(&raw).expect("Windows reads it");
        assert_eq!((v.size, v.sound), ((w, h), sound));
        let path = d.0.join(name);
        File::create_new(&path).expect("mp4");
        let profile = mp4(&v, (w, h, 12_000_000)).expect("profile");
        let to = stored(&path).expect("file");
        let (end, _) = local(false, |c| transcode(c, &v.file, &to, &profile, None));
        assert_eq!(end, Ok(()));
        std::fs::remove_file(raw).expect("raw");
        path
    }
    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_be_bytes(b[at..at + 4].try_into().expect("four"))
    }
    /// Like a phone: filmed upright (a quarter turn in the header) and with the place in it.
    pub fn as_phone(path: &Path) {
        let mut b = std::fs::read(path).expect("clip");
        let mut at = 0;
        while &b[at + 4..at + 8] != b"moov" {
            at += u32_at(&b, at) as usize;
        }
        let size = u32_at(&b, at) as usize;
        assert_eq!(at + size, b.len(), "nothing behind it moves");
        let head = b.windows(4).enumerate().filter(|(_, w)| w == b"tkhd");
        // The picture's track has a width.
        let track = head
            .map(|(i, _)| i + 4)
            .find(|&i| u32_at(&b, i + 76) > 0)
            .expect("track");
        let turn = [0u32, 0x1_0000, 0, 0xffff_0000, 0, 0, 0, 0, 0x4000_0000];
        let turn: Vec<u8> = turn.iter().flat_map(|v| v.to_be_bytes()).collect();
        b[track + 40..track + 76].copy_from_slice(&turn);
        let mut place = 31u32.to_be_bytes().to_vec();
        place.extend(b"udta\0\0\0\x17\xa9xyz\0\x0b\x15\xc7+48.8-2.35/");
        assert_eq!(place.len(), 31);
        b.extend(&place);
        b[at..at + 4].copy_from_slice(&((size + place.len()) as u32).to_be_bytes());
        std::fs::write(path, b).expect("phone clip");
    }
    /// Blue, green, red `at` seconds in: the middle, then near the right, left, top and bottom.
    fn colours(path: &Path, at: f64) -> [[u8; 3]; 5] {
        let v = look(path).expect("look");
        let frames = gif::Frames::open(&v, 64).expect("frames");
        let s = &frames.at(&[at]).expect("frame")[0];
        [(8, 8), (15, 8), (1, 8), (8, 1), (8, 15)].map(|(x, y)| {
            let i = (s.height * y / 16 * s.width + s.width * x / 16) as usize * 4;
            [s.pixels[i], s.pixels[i + 1], s.pixels[i + 2]]
        })
    }
    fn red([b, _, r]: [u8; 3]) -> bool {
        r > 120 && b < 100
    }
    fn blue([b, _, r]: [u8; 3]) -> bool {
        b > 120 && r < 100
    }
    fn one(tool: Tool, path: &Path, typed: &str) -> (Vec<Reply>, Result<PathBuf, Why>) {
        let (end, said) = local(false, |c| run(c, tool, &[path.to_owned()], typed));
        let made = match (end, made(&said), said.last()) {
            (Err(why), ..) => Err(why),
            (_, Some(p), _) => Ok(p),
            (_, _, Some(Reply::Skip(why))) => Err(*why),
            _ => panic!("no answer"),
        };
        (said, made)
    }

    #[test]
    fn a_phone_video_gets_smaller_upright_and_without_its_place() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("video");
        let path = clip(&d, "phone.mp4", (640, 480), true);
        assert_eq!(tells_place(&path), Ok(false));
        as_phone(&path);
        assert_eq!(tells_place(&path), Ok(true));
        let old = look(&path).expect("old");
        assert!(old.turned && old.sound);
        let (said, made) = one(Tool::SmallerVideo, &path, "");
        let made = made.expect("smaller");
        assert_eq!(made, d.0.join("phone (smaller).mp4"));
        assert_eq!(tells_place(&made), Ok(false));
        let new = look(&made).expect("new");
        assert!(new.sound && (new.length - old.length).abs() < 0.2);
        let bytes = made.metadata().expect("size").len();
        assert!(said.contains(&Reply::Sizes(old.bytes, bytes)) && bytes < old.bytes * 9 / 10);
        // White was at the top; a quarter turn brings it to the right, in both.
        for path in [&path, &made] {
            let [middle, right, left, top, bottom] = colours(path, 0.5);
            assert!(right.iter().all(|c| *c > 200), "{right:?}");
            assert!([middle, left, top, bottom].into_iter().all(red));
        }
        assert!(new.turned || new.size.0 < new.size.1, "upright");
        assert_eq!(d.names(), ["phone (smaller).mp4", "phone.mp4"]);
    }
    #[test]
    fn sound_only_and_silent_videos() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("sound");
        let loud = clip(&d, "loud.mp4", (160, 120), true);
        out::mark(&loud, Some(3)).expect("mark");
        let made = one(Tool::Sound, &loud, "").1.expect("sound");
        assert_eq!(made, d.0.join("loud (sound).m4a"));
        assert_eq!(out::zone(&made), Some(3));
        let profile = MediaEncodingProfile::CreateFromFileAsync(&stored(&made).expect("file"));
        let profile = within(profile.expect("ask"), WAIT).expect("profile");
        assert!(profile.Audio().expect("audio").SampleRate().expect("rate") > 0);
        assert_eq!(look(&made).err(), Some(Why::NoVideo));
        let quiet = clip(&d, "quiet.mp4", (640, 480), false);
        assert_eq!(one(Tool::Sound, &quiet, "").1, Err(Why::NoSound));
        let small = one(Tool::SmallerVideo, &quiet, "").1.expect("smaller");
        assert!(!look(&small).expect("look").sound);
        assert_eq!(
            one(Tool::SmallerVideo, &small, "").1,
            Err(Why::AlreadySmall)
        );
    }
    #[test]
    fn a_trimmed_clip_is_the_part_asked_for() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("trim");
        let path = clip(&d, "a.mp4", (320, 240), true);
        let made = one(Tool::Trim, &path, "0:01 - 0:02").1.expect("trimmed");
        assert_eq!(made, d.0.join("a (trimmed).mp4"));
        let v = look(&made).expect("look");
        assert!((v.length - 1.).abs() < 0.2, "{}", v.length);
        // The colour changes in the middle of what was asked for.
        assert!(red(colours(&made, 0.1)[0]) && blue(colours(&made, 0.8)[0]));
        for bad in ["", "0:09-0:12", "2-1"] {
            assert_eq!(one(Tool::Trim, &path, bad).1, Err(Why::Times), "{bad}");
        }
        assert_eq!(d.names(), ["a (trimmed).mp4", "a.mp4"]);
    }
    #[test]
    fn a_trim_shows_its_first_and_last_picture_and_saves_nothing() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("stills");
        let path = clip(&d, "a.mp4", (640, 480), false);
        let show = |typed: &str| {
            let (end, said) = local(false, |c| stills(c, &path, typed));
            let shown = said.into_iter().map(|r| match r {
                Reply::Still(end, ms, p) => {
                    assert_eq!((p.width, p.height), (320, 240));
                    let i = (120 * 320 + 160) * 4;
                    (end, ms, [p.pixels[i], p.pixels[i + 1], p.pixels[i + 2]])
                }
                _ => panic!("only pictures"),
            });
            (end, shown.collect::<Vec<_>>())
        };
        // Red until 1.5 s, then blue.
        let (end, shown) = show("0:02-0:09");
        assert_eq!((end, shown.len()), (Ok(()), 2));
        assert!(shown[0].1 == 2000 && blue(shown[0].2) && blue(shown[1].2));
        assert!(shown[1].1.abs_diff(3000) < 200, "ends with the clip");
        let (_, shown) = show("");
        assert!(shown[0].1 == 0 && red(shown[0].2) && blue(shown[1].2));
        assert_eq!(show("0:09-0:12").0, Err(Why::Times));
        assert_eq!(d.names(), ["a.mp4"]);
    }
    #[test]
    fn what_is_no_video_is_said_and_cancel_leaves_nothing() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("novideo");
        let text = d.0.join("text.mp4");
        std::fs::write(&text, b"not a video at all").expect("file");
        for tool in [Tool::SmallerVideo, Tool::Sound, Tool::Trim, Tool::Gif] {
            assert_eq!(one(tool, &text, "0-2").1, Err(Why::NoVideo), "{tool:?}");
        }
        let deep = (0..5).fold(d.0.clone(), |p, _| p.join("z".repeat(50)));
        std::fs::create_dir_all(&deep).expect("deep");
        std::fs::write(deep.join("a.mp4"), b"x").expect("file");
        let long = one(Tool::SmallerVideo, &deep.join("a.mp4"), "").1;
        assert_eq!(long, Err(Why::LongPath));
        // Cancelled while it works: the half-made file is gone.
        let path = clip(&d, "a.mp4", (320, 240), true);
        let v = look(&path).expect("look");
        let profile = mp4(&v, (320, 240, 6_000_000)).expect("profile");
        let (end, _) = local(true, |c| {
            let temp = make(c, &path, &v, "mp4", &profile, 6_000_000, None);
            temp.map(drop)
        });
        // So short a clip may be done before the first look at Cancel.
        assert!(matches!(end, Err(Why::Stopped) | Ok(())));
        assert!(d.names().iter().all(|n| !n.starts_with('~')));
    }
    #[test]
    fn hidden_details_become_empty_space() {
        let part = |id: &[u8], body: &[u8]| {
            let size = (8 + body.len() as u32).to_be_bytes();
            [&size[..], id, body].concat()
        };
        let head = part(b"mvhd", b"keep");
        let track = |b: &[u8]| part(b"trak", &[part(b"tkhd", b"keep"), b.to_vec()].concat());
        let make = |id: &[u8], text: &[u8]| {
            let inner = part(id, text);
            part(b"moov", &[head.clone(), track(&inner), inner].concat())
        };
        let mut file = make(b"udta", b"\xa9xyz+48.8-2.3/");
        assert_eq!(blank(&mut file), Some(()));
        assert_eq!(file, make(b"free", &[0; 14]));
        // Cannot be followed: never "clean".
        for bad in [&b"\0\0\0\x09moov"[..], b"\0\0\0\x04moov", b"\0\0\0"] {
            assert_eq!(blank(&mut bad.to_vec()), None);
        }
    }
    #[test]
    fn sizes_and_times() {
        let hd = (1920, 1080);
        assert_eq!(
            target(hd, (30, 1), 20_000_000),
            Some((1280, 720, 2_500_000))
        );
        assert_eq!(
            target((1080, 1920), (60, 1), 20_000_000),
            Some((720, 1280, 4_000_000))
        );
        assert_eq!(target(hd, (30, 1), 3_000_000), Some((1280, 720, 1_500_000)));
        assert_eq!(target((1280, 720), (30, 1), 2_600_000), None);
        assert_eq!(
            target((853, 480), (30_000, 1001), 4_000_000),
            Some((852, 480, 2_000_000))
        );
        for (typed, want) in [
            ("0:12-0:47", Some((12., 47.))),
            ("12 \u{2013} 47.5", Some((12., 47.5))),
            ("1:02:03-1:02:10", Some((3723., 3730.))),
            ("0-90", Some((0., 90.))),
            ("0:12-0:12", None),
            ("0:47-0:12", None),
            ("0:75-2:00", None),
            ("a-b", None),
            ("-5", None),
            ("inf-nan", None),
            ("1:1:1:1-2:2:2:2", None),
        ] {
            assert_eq!(times(typed), want, "{typed}");
        }
    }
}
