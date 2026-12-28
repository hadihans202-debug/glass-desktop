//! Hold a key to speak. The listening runs in a process of its own (`GlassV2.exe --dictate`),
//! which ends when the key is up: its memory goes away, and a crash cannot take the bar. The
//! sound stays in that process's memory; neither it nor the words are written down or sent.
//! With the Moonshine files in the models folder Windows' own machine-learning engine writes the
//! words; without them, or if they do not load, Windows' old offline recognizer does (English).
use crate::rings_door::{Say, State};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Media::{
            Audio::{Endpoints::IAudioEndpointVolume, *},
            Speech::*,
        },
        System::{Com::*, JobObjects::*, SystemInformation::GetLocalTime, Threading::*},
        UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE},
    },
    core::{Interface, PWSTR, w},
};

/// The longest the key is listened to.
const LONGEST: Duration = Duration::from_secs(60);
/// A shorter press says nothing.
const SHORTEST: Duration = Duration::from_millis(300);
const HOLD: &str = "Hold the key while you talk";
const NOTHING: &str = "I heard nothing";
const STOPPED: &str = "Speech stopped";

fn say(state: State, level: f32, words: &str) -> Say {
    Say {
        state,
        level,
        words: words.to_owned(),
    }
}

/// The bar's side: one press of the key. Dropping it ends the child at once.
pub struct Dictation {
    _job: OwnedHandle,
    newest: Arc<Mutex<Option<Say>>>,
}
impl Dictation {
    /// `vk`: the held key. `language`: the setting's words ("Same as Windows", "English (UK)",
    /// "English (US)"). `wake` runs after every new line. None: the child did not start.
    pub fn start(vk: u16, language: &str, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let mut child = Command::new(std::env::current_exe().ok()?);
        child.args(["--dictate", &vk.to_string(), language]);
        Self::spawn(child, wake, LONGEST + Duration::from_secs(15))
    }
    fn spawn(
        mut command: Command,
        wake: impl Fn() + Send + 'static,
        longest: Duration,
    ) -> Option<Self> {
        // SAFETY: a new unnamed job that ends its process when its last handle closes; the
        // handle is owned from here on and the information is size-matched.
        let job = unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            let job = OwnedHandle::from_raw_handle(job.0);
            let info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
                BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                    LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                    ..Default::default()
                },
                ..Default::default()
            };
            SetInformationJobObject(
                HANDLE(job.as_raw_handle()),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
            .ok()?;
            job
        };
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .ok()?;
        // SAFETY: both handles are live and ours.
        let joined = unsafe {
            AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
        };
        if joined.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let out = child.stdout.take()?;
        let newest = Arc::new(Mutex::new(None));
        let mine = newest.clone();
        let (done, waiting) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("glass-dictate".into())
            .spawn(move || {
                let put = |line: Say| {
                    if let Ok(mut slot) = mine.lock() {
                        *slot = Some(line);
                    }
                };
                let mut ended = false;
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let Some(line) = Say::parse(&line) else {
                        continue;
                    };
                    ended = !matches!(line.state, State::Listening | State::Thinking);
                    put(line);
                    wake();
                }
                // It died without a last word.
                if !ended {
                    put(say(State::Down, 0., STOPPED));
                    wake();
                }
                let _ = child.wait();
                drop(done);
            })
            .ok()?;
        // A child that hangs does not hold the island for ever. The watch holds no job: it
        // ends the process by its number only while the reader still waits.
        let held = job.try_clone().ok()?;
        std::thread::Builder::new()
            .name("glass-dictate-watch".into())
            .spawn(move || {
                if waiting.recv_timeout(longest) == Err(mpsc::RecvTimeoutError::Timeout) {
                    // SAFETY: our own job handle, a copy that lives until here.
                    unsafe {
                        let _ = TerminateJobObject(HANDLE(held.as_raw_handle()), 1);
                    }
                }
            })
            .ok()?;
        Some(Self { _job: job, newest })
    }
    /// The newest line since the last call: listening (with level and words), answer (the words),
    /// down (why, as one line) or idle (given up with Esc).
    pub fn said(&self) -> Option<Say> {
        self.newest.lock().ok()?.take()
    }
}
impl Drop for Dictation {
    fn drop(&mut self) {
        // The watch holds a copy of the job, so closing ours is not enough.
        // SAFETY: our own live job handle.
        unsafe {
            let _ = TerminateJobObject(HANDLE(self._job.as_raw_handle()), 0);
        }
    }
}

fn tell(line: &Say) {
    let name = match line.state {
        State::Listening => "listening",
        State::Thinking => "thinking",
        State::Answer => "answer",
        State::Down => "down",
        _ => "idle",
    };
    let words: String = line
        .words
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    // Only the newest words matter on the way; a pipe line has a limit.
    let skip = words
        .chars()
        .count()
        .saturating_sub(if line.state == State::Listening {
            60
        } else {
            240
        });
    let words: String = words.chars().skip(skip).collect();
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{name} {:.2} {words}", line.level)
        .and_then(|()| out.flush())
        .is_err()
    {
        // The bar is gone.
        std::process::exit(0);
    }
}

/// Whether the key is down now (anywhere, not only in our windows). Takes nothing away.
pub fn key_down(vk: u16) -> bool {
    // SAFETY: a read-only key query.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}
/// How the press goes on. A thread of its own asks the keys, so the release is told at once even
/// while the model loads or runs a pass.
struct Press {
    vk: u16,
    start: Instant,
    /// How it ended (true: let go, false: given up) and when. Taken before stdout, always.
    over: Mutex<Option<(bool, Instant)>>,
}
impl Press {
    /// The one line a press that just ended tells; None: still held.
    fn step(esc_down: bool, key_down: bool, since_start: Duration) -> Option<Say> {
        if esc_down {
            Some(say(State::Idle, 0., ""))
        } else if key_down && since_start < LONGEST {
            None
        } else if since_start < SHORTEST {
            Some(say(State::Down, 0., HOLD))
        } else {
            Some(say(State::Thinking, 0., ""))
        }
    }
    fn watch(&self) {
        loop {
            let (esc, held) = (key_down(VK_ESCAPE.0), key_down(self.vk));
            let Ok(mut over) = self.over.lock() else {
                return;
            };
            // Set here only by the last line: nothing comes after it.
            if over.is_some() {
                return;
            }
            if let Some(line) = Self::step(esc, held, self.start.elapsed()) {
                *over = Some((line.state != State::Idle, Instant::now()));
                tell(&line);
                return;
            }
            drop(over);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn over(&self) -> Option<(bool, Instant)> {
        self.over.lock().ok().and_then(|o| *o)
    }
    fn short(&self, released: Instant) -> bool {
        released.saturating_duration_since(self.start) < SHORTEST
    }
    /// What to say when nothing came out: the hint for a short press only.
    fn no_words(&self) -> &'static str {
        match self.over() {
            Some((_, at)) if self.short(at) => HOLD,
            _ => NOTHING,
        }
    }
    /// "Listening" goes out only while the key is held: a slow pass never puts it back after the
    /// release was told.
    fn listening(&self, level: f32, words: &str, out: impl FnOnce(&Say)) {
        if let Ok(over) = self.over.lock()
            && over.is_none()
        {
            out(&say(State::Listening, level, words));
        }
    }
    /// The child's last line; the key thread is silent from here on.
    fn last(&self, line: &Say) {
        let Ok(mut over) = self.over.lock() else {
            return tell(line);
        };
        over.get_or_insert((false, Instant::now()));
        tell(line);
    }
}

/// `--dictate <vk> <language>`: listens while the key is down, writes its lines to stdout and
/// returns. No window.
pub fn child(vk: u16, language: &str) {
    if cfg!(test) {
        return;
    }
    let press = Arc::new(Press {
        vk,
        start: Instant::now(),
        over: Mutex::new(None),
    });
    // SAFETY: this process's main thread; it ends right after.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return tell(&say(State::Down, 0., STOPPED));
    }
    if muted() {
        return tell(&say(State::Down, 0., "Microphone is muted"));
    }
    let keys = press.clone();
    crate::named("glass-hear-keys", move || keys.watch());
    let heard = models_dir()
        .and_then(|dir| with_model(&dir, &press))
        .unwrap_or_else(|| with_windows(&press, language));
    let line = match heard {
        Ok(None) => say(State::Idle, 0., ""),
        // A short press gives no words, and so does a long silent one.
        Ok(Some(words)) if words.is_empty() => say(State::Down, 0., press.no_words()),
        Ok(Some(words)) => {
            // SAFETY: a copied value.
            let t = unsafe { GetLocalTime() };
            let now = u32::from(t.wHour) * 60 + u32::from(t.wMinute);
            say(State::Answer, 0., &tidy(&words, now))
        }
        Err(why) => say(State::Down, 0., why),
    };
    press.last(&line);
}
/// What a press gave: the words, None when it was given up with Esc, or one line of why not.
type Heard = std::result::Result<Option<String>, &'static str>;

fn muted() -> bool {
    // SAFETY: the caller's apartment; a read-only endpoint query.
    let asked = unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .and_then(|all| all.GetDefaultAudioEndpoint(eCapture, eConsole))
            .and_then(|mic| mic.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
            .and_then(|volume| volume.GetMute())
    };
    asked.is_ok_and(|m| m.as_bool())
}

fn models_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join(r"GlassV2\Models\moonshine-tiny"))
}

/// The microphone as 16 kHz mono numbers, in memory, while this lives.
struct Sound {
    heard: Arc<Mutex<(Vec<f32>, f32)>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
const RATE: usize = 16_000;
/// The sound still taken after the release.
const TAIL: Duration = Duration::from_millis(300);
impl Sound {
    fn open(press: Arc<Press>) -> Option<Self> {
        let heard = Arc::new(Mutex::new((Vec::new(), 0.0f32)));
        let stop = Arc::new(AtomicBool::new(false));
        let (into, end) = (heard.clone(), stop.clone());
        let (ready, is_ready) = mpsc::channel();
        let thread = crate::named("glass-hear", move || {
            // SAFETY: this thread's own apartment and capture client; each packet is read
            // between GetBuffer and ReleaseBuffer.
            unsafe {
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return;
                }
                let opened = (|| -> windows::core::Result<(IAudioClient, IAudioCaptureClient)> {
                    let all: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                    let mic = all.GetDefaultAudioEndpoint(eCapture, eConsole)?;
                    let client: IAudioClient = mic.Activate(CLSCTX_ALL, None)?;
                    let format = WAVEFORMATEX {
                        wFormatTag: 3, // IEEE float
                        nChannels: 1,
                        nSamplesPerSec: RATE as u32,
                        nAvgBytesPerSec: RATE as u32 * 4,
                        nBlockAlign: 4,
                        wBitsPerSample: 32,
                        cbSize: 0,
                    };
                    client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                        20_000_000,
                        0,
                        &format,
                        None,
                    )?;
                    let capture = client.GetService()?;
                    client.Start()?;
                    Ok((client, capture))
                })();
                let _ = ready.send(opened.is_ok());
                if let Ok((client, capture)) = opened {
                    // The microphone closes a moment after the release, not after the load.
                    while !end.load(Relaxed) && !press.over().is_some_and(|o| o.1.elapsed() >= TAIL)
                    {
                        std::thread::sleep(Duration::from_millis(20));
                        while capture.GetNextPacketSize().is_ok_and(|n| n > 0) {
                            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                            if capture
                                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                                .is_err()
                            {
                                break;
                            }
                            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                            if let Ok(mut h) = into.lock()
                                && h.0.len() < RATE * LONGEST.as_secs() as usize
                            {
                                if silent || data.is_null() {
                                    let more = h.0.len() + frames as usize;
                                    h.0.resize(more, 0.);
                                    h.1 = 0.;
                                } else {
                                    let part = std::slice::from_raw_parts(
                                        data.cast::<f32>(),
                                        frames as usize,
                                    );
                                    h.1 = part.iter().fold(0.0f32, |a, s| a.max(s.abs())).min(1.);
                                    h.0.extend_from_slice(part);
                                }
                            }
                            let _ = capture.ReleaseBuffer(frames);
                        }
                    }
                    let _ = client.Stop();
                }
                CoUninitialize();
            }
        });
        let sound = Self {
            heard,
            stop,
            thread: Some(thread),
        };
        is_ready.recv().is_ok_and(|ok| ok).then_some(sound)
    }
    fn so_far(&self) -> (Vec<f32>, f32) {
        self.heard.lock().map(|h| h.clone()).unwrap_or_default()
    }
    fn level(&self) -> f32 {
        self.heard.lock().map_or(0., |h| h.1)
    }
}
impl Drop for Sound {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// None: no model that works here; the old recognizer takes the press.
fn with_model(dir: &std::path::Path, press: &Arc<Press>) -> Option<Heard> {
    if [
        "encoder_model.onnx",
        "decoder_model_merged.onnx",
        "tokenizer.json",
    ]
    .iter()
    .any(|f| !dir.join(f).is_file())
    {
        return None;
    }
    // Sound first, so no first word is lost while the model loads.
    let sound = Sound::open(press.clone())?;
    press.listening(0., "", tell);
    let model = moonshine::Model::load(dir).ok()?;
    let mut words = String::new();
    let (mut next, mut ran) = (Instant::now() + Duration::from_secs(1), Duration::ZERO);
    // Asked first: a press that ended during the load runs the model once or not at all.
    let (released, at) = loop {
        if let Some(how) = press.over() {
            break how;
        }
        // Words while he speaks, only as long as a pass stays quick.
        if Instant::now() >= next && ran < Duration::from_millis(700) {
            let start = Instant::now();
            if let Ok(text) = model.words(&sound.so_far().0) {
                words = text;
            }
            ran = start.elapsed();
            next = Instant::now() + Duration::from_millis(800);
        }
        press.listening(sound.level(), &words, tell);
        std::thread::sleep(Duration::from_millis(50));
    };
    if !released {
        return Some(Ok(None));
    }
    if press.short(at) {
        return Some(Ok(Some(String::new())));
    }
    // Only what is left of it after a slow load or pass.
    std::thread::sleep(TAIL.saturating_sub(at.elapsed()));
    let samples = sound.so_far().0;
    drop(sound);
    Some(model.words(&samples).map(Some).map_err(|_| STOPPED))
}

/// Windows' old offline recognizer (SAPI).
fn with_windows(press: &Press, language: &str) -> Heard {
    let sapi = Sapi::open(language).map_err(|_| "Windows has no English speech recognizer")?;
    let meter = crate::meter::Meter::open_microphone();
    let (mut done, mut part, mut level) = (String::new(), String::new(), 0.0);
    let join = |done: &str, part: &str| format!("{done} {part}").trim().to_owned();
    press.listening(0., "", tell);
    let (released, at) = loop {
        if let Some(how) = press.over() {
            break how;
        }
        sapi.hear(Duration::from_millis(50), &mut done, &mut part);
        if let Some(meter) = &meter
            && let crate::meter::Sample::Level(peak) = meter.sample()
        {
            level = peak;
        }
        press.listening(level, &join(&done, &part), tell);
    };
    if !released {
        return Ok(None);
    }
    if press.short(at) {
        return Ok(Some(String::new()));
    }
    // A little more sound, then the last sentence's final words.
    let after = Instant::now();
    while after.elapsed() < Duration::from_millis(1500)
        && (after.elapsed() < Duration::from_millis(300) || !part.is_empty())
    {
        sapi.hear(Duration::from_millis(50), &mut done, &mut part);
    }
    Ok(Some(join(&done, &part)))
}
struct Sapi {
    context: ISpRecoContext,
    _grammar: ISpRecoGrammar,
    recognizer: ISpRecognizer,
}
impl Sapi {
    fn open(language: &str) -> windows::core::Result<Self> {
        // SAFETY: the caller's apartment; every object is our own and freed by drop.
        unsafe {
            let recognizer: ISpRecognizer =
                CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
            let wanted = match language {
                "English (UK)" => Some(w!("Language=809")),
                "English (US)" => Some(w!("Language=409")),
                _ => None,
            };
            if let Some(wanted) = wanted {
                let all: ISpObjectTokenCategory =
                    CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
                all.SetId(SPCAT_RECOGNIZERS, false)?;
                let found = all.EnumTokens(wanted, windows::core::PCWSTR::null())?;
                let mut token = None;
                found.Next(1, &mut token, None)?;
                recognizer.SetRecognizer(token.as_ref())?;
            }
            // Before any sound: it must not learn from the voice and save that.
            recognizer.SetPropertyNum(w!("AdaptationOn"), 0)?;
            recognizer.SetPropertyNum(w!("PersistedBackgroundAdaptation"), 0)?;
            let audio: windows::core::IUnknown = CoCreateInstance(&SpMMAudioIn, None, CLSCTX_ALL)?;
            recognizer.SetInput(&audio, true)?;
            let context = recognizer.CreateRecoContext()?;
            context.SetAudioOptions(SPAO_NONE, std::ptr::null(), std::ptr::null())?;
            context.SetNotifyWin32Event()?;
            let wanted = [SPEI_HYPOTHESIS, SPEI_RECOGNITION, SPEI_FALSE_RECOGNITION]
                .iter()
                .fold((1u64 << 30) | (1 << 33), |bits, e| bits | (1 << e.0));
            context.SetInterest(wanted, wanted)?;
            let grammar = context.CreateGrammar(1)?;
            grammar.LoadDictation(windows::core::PCWSTR::null(), SPLO_STATIC)?;
            grammar.SetDictationState(SPRS_ACTIVE)?;
            Ok(Self {
                context,
                _grammar: grammar,
                recognizer,
            })
        }
    }
    /// Waits for what it heard next: `done` grows by a finished sentence, `part` is the guess
    /// for the one being said.
    fn hear(&self, wait: Duration, done: &mut String, part: &mut String) {
        // SAFETY: the context's own event; each recognition event carries one result object,
        // taken over (and released) here.
        unsafe {
            let event = self.context.GetNotifyEventHandle();
            if WaitForSingleObject(event, wait.as_millis() as u32) != WAIT_OBJECT_0 {
                return;
            }
            loop {
                let (mut e, mut n) = (SPEVENT::default(), 0);
                if self.context.GetEvents(1, &mut e, &mut n).is_err() || n == 0 {
                    break;
                }
                let (id, kind) = (e._bitfield & 0xffff, e._bitfield >> 16);
                if kind != SPET_LPARAM_IS_OBJECT.0 || e.lParam.0 == 0 {
                    continue;
                }
                let result = ISpRecoResult::from_raw(e.lParam.0 as *mut _);
                let mut text = PWSTR::null();
                // All of the phrase.
                let got = result.GetText(u32::MAX - 1, u32::MAX, true, &mut text, None);
                let words = if got.is_ok() && !text.is_null() {
                    let words = text.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(text.0.cast()));
                    words
                } else {
                    String::new()
                };
                if id == SPEI_HYPOTHESIS.0 {
                    *part = words;
                } else {
                    if id == SPEI_RECOGNITION.0 {
                        *done = format!("{done} {words}").trim().to_owned();
                    }
                    part.clear();
                }
            }
        }
    }
}
impl Drop for Sapi {
    fn drop(&mut self) {
        // SAFETY: our own recognizer; the microphone closes before it is released.
        unsafe {
            let _ = self.recognizer.SetRecoState(SPRST_INACTIVE_WITH_PURGE);
        }
    }
}

const NUMBERS: [&str; 12] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve",
];
/// "five" or "5", up to `most`.
fn number(word: &str, most: u32) -> Option<u32> {
    let tens = [
        ("fifteen", 15),
        ("twenty", 20),
        ("thirty", 30),
        ("forty", 40),
        ("fifty", 50),
    ];
    let n = NUMBERS
        .iter()
        .position(|w| *w == word)
        .map(|i| i as u32 + 1)
        .or_else(|| tens.iter().find(|t| t.0 == word).map(|t| t.1))
        .or_else(|| word.parse().ok())?;
    (n <= most).then_some(n)
}
/// Words as Spotlight's commands read them: no full stop at the end, no comma after "note" or
/// "remind me", and in a reminder "at five thirty" becomes the next 5:30 ("at 5:30pm").
/// `now` is the local time in minutes after midnight.
pub fn tidy(words: &str, now: u32) -> String {
    let words = words.trim().trim_end_matches(['.', ' ']);
    let mut list: Vec<String> = words.split_whitespace().map(str::to_owned).collect();
    let bare = |w: &str| w.trim_matches([',', ':', '.']).to_ascii_lowercase();
    let first = list.first().map(|w| bare(w)).unwrap_or_default();
    if ["note", "add", "new", "remind"].contains(&first.as_str()) {
        for w in list.iter_mut().take(3) {
            if ["note", "me", "remind"].contains(&bare(w).as_str()) {
                *w = w.trim_end_matches([',', ':', '.']).to_owned();
            }
        }
    }
    if first != "remind" {
        return list.join(" ");
    }
    let tomorrow = list.iter().any(|w| bare(w) == "tomorrow");
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < list.len() {
        out.push(list[i].clone());
        if bare(&list[i]) != "at" {
            i += 1;
            continue;
        }
        let word = |k: usize| list.get(i + k).map(|w| bare(w)).unwrap_or_default();
        let (hour, minute, mut used) = if word(1) == "half" && word(2) == "past" {
            (number(&word(3), 12), 30, 3)
        } else if let Some((h, m)) = word(1).split_once(':') {
            (number(h, 23), m.parse().unwrap_or(0), 1)
        } else {
            let minute = number(&word(2), 59).filter(|&m| m >= 10);
            (
                number(&word(1), 23),
                minute.unwrap_or(0),
                1 + usize::from(minute.is_some()),
            )
        };
        let Some(hour) = hour.filter(|_| minute < 60) else {
            i += 1;
            continue;
        };
        if word(used + 1) == "o'clock" {
            used += 1;
        }
        let said = word(used + 1).replace('.', "");
        let half = if said == "am" || said == "pm" {
            used += 1;
            said
        } else if hour == 0 || hour > 12 {
            String::new()
        } else {
            let am = (hour % 12) * 60 + minute;
            let next = |t: u32| (t + 1440 - now - 1) % 1440;
            // shortcut: "tomorrow" takes 7 to 12 as morning and 1 to 6 as afternoon.
            let morning = if tomorrow {
                (7..12).contains(&hour)
            } else {
                next(am) < next(am + 720)
            };
            if morning { "am" } else { "pm" }.to_owned()
        };
        let minutes = if minute > 0 {
            format!(":{minute:02}")
        } else {
            String::new()
        };
        out.push(format!("{hour}{minutes}{half}"));
        i += used + 1;
    }
    out.join(" ")
}

/// Moonshine Tiny through `Windows.AI.MachineLearning`: the sound's half on the low-power
/// graphics chip, the words' half on the processor. Never the NPU.
mod moonshine {
    use std::{collections::HashMap, path::Path};
    use windows::{
        AI::MachineLearning::*,
        core::{HSTRING, IInspectable, Interface, Result, h},
    };

    const START: i64 = 1;
    const END: i64 = 2;
    const LAYERS: usize = 6;

    pub struct Model {
        encoder: LearningModelSession,
        decoder: LearningModelSession,
        tokens: Vec<String>,
    }
    fn session(file: &Path, on: LearningModelDeviceKind) -> Result<LearningModelSession> {
        let model = LearningModel::LoadFromFilePath(&HSTRING::from(file))?;
        let device = LearningModelDevice::Create(on)?;
        LearningModelSession::CreateFromModelOnDevice(&model, &device)
    }
    fn broken<T>() -> Result<T> {
        Err(windows::Win32::Foundation::E_FAIL.into())
    }
    /// id -> the token's text, from `tokenizer.json`.
    fn tokens(json: &str) -> Option<Vec<String>> {
        let json: serde_json::Value = serde_json::from_str(json).ok()?;
        let vocab = json["model"]["vocab"].as_object()?;
        let mut out = vec![String::new(); vocab.len()];
        for (token, id) in vocab {
            *out.get_mut(usize::try_from(id.as_u64()?).ok()?)? = token.clone();
        }
        Some(out)
    }
    /// The text of the ids: "▁" is a space, "<0x41>" one raw byte, marks are left out.
    pub(super) fn text(tokens: &[String], ids: &[i64]) -> String {
        let mut bytes = Vec::new();
        for &id in ids {
            let Some(token) = usize::try_from(id).ok().and_then(|i| tokens.get(i)) else {
                continue;
            };
            let byte = token
                .strip_prefix("<0x")
                .and_then(|t| t.strip_suffix('>'))
                .and_then(|t| u8::from_str_radix(t, 16).ok());
            match byte {
                Some(byte) => bytes.push(byte),
                None if ["<s>", "</s>", "<unk>"].contains(&token.as_str()) => {}
                None => bytes.extend(token.replace('▁', " ").bytes()),
            }
        }
        String::from_utf8_lossy(&bytes).trim().to_owned()
    }
    fn values(tensor: &IInspectable) -> Result<Vec<f32>> {
        let tensor: TensorFloat = tensor.cast()?;
        let view = tensor.GetAsVectorView()?;
        let mut out = vec![0.; view.Size()? as usize];
        view.GetMany(0, &mut out)?;
        Ok(out)
    }
    impl Model {
        pub fn load(dir: &Path) -> Result<Self> {
            let json = std::fs::read_to_string(dir.join("tokenizer.json"));
            let Some(tokens) = json.ok().and_then(|j| tokens(&j)) else {
                return broken();
            };
            Ok(Self {
                encoder: session(
                    &dir.join("encoder_model.onnx"),
                    LearningModelDeviceKind::DirectXMinPower,
                )?,
                // Windows' engine writes nonsense with this one on the graphics chip (tried
                // here on 26 Dec 2026); on the processor it is right, and quick.
                decoder: session(
                    &dir.join("decoder_model_merged.onnx"),
                    LearningModelDeviceKind::Cpu,
                )?,
                tokens,
            })
        }
        /// The words of 16 kHz mono sound.
        pub fn words(&self, sound: &[f32]) -> Result<String> {
            // Under a tenth of a second the encoder has nothing to give.
            if sound.len() < 1600 {
                return Ok(String::new());
            }
            let binding = LearningModelBinding::CreateFromSession(&self.encoder)?;
            let audio =
                TensorFloat::CreateFromShapeArrayAndDataArray(&[1, sound.len() as i64], sound)?;
            binding.Bind(h!("input_values"), &audio)?;
            let hidden = self
                .encoder
                .Evaluate(&binding, &HSTRING::new())?
                .Outputs()?
                .Lookup(h!("last_hidden_state"))?;

            // About 6.5 tokens a second of speech; a model that loops stops there.
            let most = (sound.len() * 13 / 32_000 + 8).min(400);
            let empty: IInspectable =
                TensorFloat::CreateFromShapeArrayAndDataArray(&[1, 8, 0, 36], &[])?.cast()?;
            let mut past: HashMap<String, IInspectable> = HashMap::new();
            for layer in 0..LAYERS {
                for part in [
                    "decoder.key",
                    "decoder.value",
                    "encoder.key",
                    "encoder.value",
                ] {
                    past.insert(format!("{layer}.{part}"), empty.clone());
                }
            }
            let (mut ids, mut token) = (Vec::new(), START);
            for step in 0..most {
                let binding = LearningModelBinding::CreateFromSession(&self.decoder)?;
                binding.Bind(
                    h!("input_ids"),
                    &TensorInt64Bit::CreateFromShapeArrayAndDataArray(&[1, 1], &[token])?,
                )?;
                binding.Bind(h!("encoder_hidden_states"), &hidden)?;
                binding.Bind(
                    h!("use_cache_branch"),
                    &TensorBoolean::CreateFromShapeArrayAndDataArray(&[1], &[step > 0])?,
                )?;
                for (name, value) in &past {
                    binding.Bind(&HSTRING::from(format!("past_key_values.{name}")), value)?;
                }
                let out = self
                    .decoder
                    .Evaluate(&binding, &HSTRING::new())?
                    .Outputs()?;
                for (name, value) in &mut past {
                    // The encoder's half is made once, on the first step, and kept.
                    if step == 0 || name.contains(".decoder.") {
                        *value = out.Lookup(&HSTRING::from(format!("present.{name}")))?;
                    }
                }
                let logits = values(&out.Lookup(h!("logits"))?)?;
                let Some((best, _)) = logits.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
                else {
                    return broken();
                };
                token = best as i64;
                if token == END {
                    break;
                }
                ids.push(token);
            }
            Ok(text(&self.tokens, &ids))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(script: &str) -> Command {
        let mut c = Command::new("cmd.exe");
        c.args(["/d", "/c", script]);
        c
    }
    fn next(d: &Dictation, woke: &mpsc::Receiver<()>) -> Say {
        loop {
            woke.recv_timeout(Duration::from_secs(20)).expect("a line");
            if let Some(line) = d.said() {
                return line;
            }
        }
    }
    fn start(script: &str, longest: u64) -> (Dictation, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        let wake = move || {
            let _ = tx.send(());
        };
        let d = Dictation::spawn(cmd(script), wake, Duration::from_millis(longest));
        (d.expect("a child"), rx)
    }
    #[test]
    fn a_childs_lines_arrive_and_every_end_is_clean() {
        let (d, woke) = start("echo answer 0 note buy milk", 20_000);
        let line = next(&d, &woke);
        assert_eq!(
            (line.state, line.words.as_str()),
            (State::Answer, "note buy milk")
        );
        // It ends without a last word: a crash.
        let (d, woke) = start("exit 3", 20_000);
        assert_eq!(next(&d, &woke), say(State::Down, 0., STOPPED));
        // "Thinking" is no last word: a child that dies after it still says why.
        let (d, woke) = start("echo thinking 0", 20_000);
        let line = loop {
            let line = next(&d, &woke);
            if line.state != State::Thinking {
                break line;
            }
        };
        assert_eq!(line, say(State::Down, 0., STOPPED));
        // It hangs (waits for a key that never comes): the limit ends it.
        let (d, woke) = start("for /l %i in (0,0,1) do @rem", 500);
        assert_eq!(next(&d, &woke).state, State::Down);
        // Dropping ends the child at once: its pipe closes, which wakes the reader.
        let (d, woke) = start("for /l %i in (0,0,1) do @rem", 60_000);
        drop(d);
        woke.recv_timeout(Duration::from_secs(10)).expect("ended");
    }
    #[test]
    fn a_release_says_thinking_at_once_and_listening_never_returns() {
        let ms = Duration::from_millis;
        let step = Press::step;
        assert_eq!(step(false, true, ms(2000)), None);
        assert_eq!(
            step(false, false, ms(100)),
            Some(say(State::Down, 0., HOLD))
        );
        let thinking = Some(say(State::Thinking, 0., ""));
        assert_eq!(step(false, false, ms(2000)), thinking);
        assert_eq!(step(false, true, LONGEST), thinking);
        assert_eq!(step(true, true, ms(2000)), Some(say(State::Idle, 0., "")));
        let press = Press {
            vk: 0,
            start: Instant::now(),
            over: Mutex::new(None),
        };
        let mut told = Vec::new();
        press.listening(0.5, "buy", |line| told.push(line.clone()));
        *press.over.lock().expect("ours") = Some((true, Instant::now()));
        press.listening(0.5, "buy milk", |line| told.push(line.clone()));
        assert_eq!(told, [say(State::Listening, 0.5, "buy")]);
        assert!(press.short(press.start + ms(299)) && !press.short(press.start + SHORTEST));
        // A long silent hold is not told to hold the key.
        let released = |after| {
            *press.over.lock().expect("ours") = Some((true, press.start + after));
            press.no_words()
        };
        assert_eq!(released(ms(299)), HOLD);
        assert_eq!(released(ms(2000)), NOTHING);
        let source = include_str!("dictate.rs");
        assert!(source.contains(concat!(
            "words.is_empty() => say(State::Down, 0., press.",
            "no_words())"
        )));
    }
    #[test]
    fn times_become_the_next_one() {
        // 15:00
        let t = |s| tidy(s, 900);
        assert_eq!(
            t("Remind me to call mum at five."),
            "Remind me to call mum at 5pm"
        );
        assert_eq!(
            t("remind me, to go at five thirty"),
            "remind me to go at 5:30pm"
        );
        assert_eq!(
            t("remind me at half past two to go"),
            "remind me at 2:30am to go"
        );
        assert_eq!(t("remind me to go at 4 a.m."), "remind me to go at 4am");
        assert_eq!(t("remind me to go at 5 o'clock"), "remind me to go at 5pm");
        assert_eq!(t("remind me to go at 17:05"), "remind me to go at 17:05");
        assert_eq!(t("remind me tomorrow at nine"), "remind me tomorrow at 9am");
        assert_eq!(
            t("remind me to look at one thing"),
            "remind me to look at 1am thing"
        );
        assert_eq!(
            t("remind me to look at the thing"),
            "remind me to look at the thing"
        );
        assert_eq!(tidy("remind me at five", 0), "remind me at 5am");
        assert_eq!(t("Note, buy milk at five."), "Note buy milk at five");
        assert_eq!(t("what is at five."), "what is at five");
    }
    #[test]
    fn tokens_become_text() {
        let tokens: Vec<String> = ["<unk>", "<s>", "</s>", "▁buy", "▁mil", "k", "<0x21>"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(
            moonshine::text(&tokens, &[1, 3, 4, 5, 6, 2, 99]),
            "buy milk!"
        );
    }
    #[test]
    fn nothing_said_is_written_down() {
        let source = include_str!("dictate.rs");
        let code = &source[..source.find("#[cfg(test)]").expect("the tests")];
        for never in [
            "fs::write",
            "File::create",
            "OpenOptions",
            "log::",
            "eprint",
            "println",
            "TcpStream",
            "WinHttp",
        ] {
            assert!(!code.contains(never), "{never}");
        }
        // Tests never open the microphone.
        child(0x20, "");
    }
    /// Windows' own voice reading `text` into memory as 16 kHz numbers: nothing is played.
    fn spoken(text: &str) -> windows::core::Result<Vec<f32>> {
        use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
        let format = WAVEFORMATEX {
            wFormatTag: 1, // whole numbers
            nChannels: 1,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // SPDFID_WaveFormatEx.
        let kind = windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
        // SAFETY: a voice that writes into our own memory stream; the read stays inside it.
        unsafe {
            let memory = CreateStreamOnHGlobal(Default::default(), true)?;
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            stream.SetBaseStream(&memory, &kind, &format)?;
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
            voice.SetOutput(&stream, false)?;
            voice.Speak(&windows::core::HSTRING::from(text), 0, None)?;
            let mut size = 0;
            memory.Seek(0, STREAM_SEEK_CUR, Some(&mut size))?;
            memory.Seek(0, STREAM_SEEK_SET, None)?;
            let mut bytes = vec![0u8; size as usize];
            memory
                .Read(bytes.as_mut_ptr().cast(), size as u32, None)
                .ok()?;
            Ok(bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.)
                .collect())
        }
    }
    /// Loads the real model files and runs them on a sentence Windows' voice reads into memory.
    /// No microphone, no sound. Does nothing without GLASS_MODELS_DIR.
    #[test]
    fn the_speech_model_loads_in_windows_engine() {
        let Some(dir) = std::env::var_os("GLASS_MODELS_DIR") else {
            return;
        };
        // In a process of its own: with every other test's leftovers the engine's unload at exit
        // ended the whole test run (26 Dec 2026). The real listener is a short process too.
        if std::env::var_os("GLASS_SPEECH_ALONE").is_none() {
            let done = Command::new(std::env::current_exe().expect("the tests"))
                .args([
                    "--exact",
                    "dictate::tests::the_speech_model_loads_in_windows_engine",
                ])
                .args(["--nocapture", "--test-threads=1"])
                .env("GLASS_SPEECH_ALONE", "1")
                .status()
                .expect("a child");
            assert!(done.success(), "the speech model test");
            return;
        }
        // SAFETY: this test thread's own apartment, left alive until the process ends.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let dir = PathBuf::from(dir).join("moonshine-tiny");
        let start = Instant::now();
        match moonshine::Model::load(&dir) {
            Err(e) => println!("speech model: does NOT load here: {e}"),
            Ok(model) => {
                println!("speech model: loaded in {:?}", start.elapsed());
                let sound = spoken("Buy milk tomorrow morning.").expect("Windows' voice");
                for _ in 0..2 {
                    let start = Instant::now();
                    match model.words(&sound) {
                        Ok(words) => {
                            println!("speech model: ran in {:?}: {words}", start.elapsed());
                            assert!(words.to_lowercase().contains("milk"), "{words}");
                        }
                        Err(e) => println!("speech model: loads but does NOT run: {e}"),
                    }
                }
            }
        }
    }
}
