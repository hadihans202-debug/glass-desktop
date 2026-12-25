//! One cloud AI layer for Glass V2 apps (ModePicker now, FRIDAY later). Owner, 2026-12-19:
//! "use different AI api randomly based on tasks" and no local models. Each request names a
//! `Task`; a provider is picked at random, weighted by how well it suits the task, among those
//! with a key, not cooling down after a failure, within their daily budget and big enough for
//! the request; on failure the next one is tried until the time limit. Every text passes the
//! privacy `gate` first. Keys live only in Windows Credential Manager, under FRIDAY's names.
//! An `Err` means "use your rule-based answer", never a reason to show an error.
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime};

pub mod gate;
pub mod schedule;

#[cfg(windows)]
mod live;
#[cfg(windows)]
pub use live::{Live, https_post};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// A plan as JSON (big input).
    Plan,
    /// Cleanup advice.
    Cleanup,
    /// Explain something (heat, Wi-Fi, a driver).
    Explain,
    /// A short chat answer (Ask ModePicker).
    Chat,
    /// A daily or weekly summary (big input).
    Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Gemini's own generateContent (it enforces a response schema).
    Gemini,
    /// OpenAI-compatible /chat/completions.
    OpenAi,
}

pub struct Provider {
    /// FRIDAY's id: the key is "Glass FRIDAY/<id>" (see `key_targets`).
    pub id: &'static str,
    pub name: &'static str,
    /// Fixed host and path: a key can only ever go to its own provider.
    pub host: &'static str,
    pub path: &'static str,
    pub model: &'static str,
    pub format: Format,
    /// Takes `response_format: json_object`.
    pub json_mode: bool,
    /// Tokens per request on the free tier (0: no practical limit).
    pub max_input: usize,
    /// Default requests per day: kept well under the free tier, which FRIDAY shares.
    pub daily: u32,
    /// How much it suits each `Task` (index = task as usize); 0 = never.
    pub weights: [u8; 5],
}

// shortcut: model names are FRIDAY's 19 Dec picks and fixed here (FRIDAY lets the owner change
// them in its settings); Cloudflare (needs an account id) and keyless OVH are left out.
pub static PROVIDERS: [Provider; 6] = [
    Provider {
        id: "gemini",
        name: "Gemini",
        host: "generativelanguage.googleapis.com",
        path: "/v1beta/models/gemini-flash-latest:generateContent",
        model: "gemini-flash-latest",
        format: Format::Gemini,
        json_mode: true,
        max_input: 0,
        daily: 40,
        weights: [5, 4, 4, 3, 5],
    },
    Provider {
        id: "groq",
        name: "Groq",
        host: "api.groq.com",
        path: "/openai/v1/chat/completions",
        model: "openai/gpt-oss-120b",
        format: Format::OpenAi,
        json_mode: true,
        max_input: 6000,
        daily: 200,
        weights: [2, 3, 4, 5, 2],
    },
    Provider {
        id: "openrouter",
        name: "OpenRouter",
        host: "openrouter.ai",
        path: "/api/v1/chat/completions",
        model: "nvidia/nemotron-3-ultra-550b-a55b:free",
        format: Format::OpenAi,
        json_mode: false,
        max_input: 0,
        daily: 20,
        weights: [2, 2, 2, 1, 2],
    },
    Provider {
        id: "nvidia",
        name: "NVIDIA",
        host: "integrate.api.nvidia.com",
        path: "/v1/chat/completions",
        model: "nvidia/nemotron-3-ultra-550b-a55b",
        format: Format::OpenAi,
        json_mode: false,
        max_input: 0,
        daily: 100,
        weights: [3, 3, 3, 2, 3],
    },
    Provider {
        id: "axforge",
        name: "AxForge",
        host: "api.axforge.ai",
        path: "/v1/chat/completions",
        model: "qwen3.8-27b",
        format: Format::OpenAi,
        json_mode: false,
        max_input: 0,
        daily: 50,
        weights: [1, 1, 2, 2, 1],
    },
    Provider {
        id: "cohere",
        name: "Cohere",
        host: "api.cohere.ai",
        path: "/compatibility/v1/chat/completions",
        model: "command-a-03-2025",
        format: Format::OpenAi,
        json_mode: false,
        max_input: 0,
        daily: 25,
        weights: [1, 1, 1, 1, 1],
    },
];

/// All providers' requests per day (ModePicker's share; FRIDAY counts its own).
pub const DAILY_CAP: u32 = 150;

/// Credential Manager targets for a provider's key, first found wins. Gemini also takes
/// ModePicker's own key, so a key saved in either app works for both.
pub fn key_targets(id: &str) -> Vec<String> {
    let friday = format!("Glass FRIDAY/{id}");
    match id {
        "gemini" => vec!["ModePicker Gemini".into(), friday],
        _ => vec![friday],
    }
}

/// What the transport reports instead of a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    NoKey,
    /// No connection, or no answer in time.
    Offline,
    /// Sent, then no answer (or a broken one): the provider may have counted it.
    Late,
    /// Any HTTP status but 2xx.
    Status(u16),
}

/// The outside world, and the only way out of this crate: `Live` reads keys from Credential
/// Manager and posts over WinHTTP; tests use fakes.
pub trait Net {
    fn has_key(&self, p: &Provider) -> bool;
    /// POSTs `body` to the provider's fixed endpoint with its key; at most 256 KiB back.
    fn post(&mut self, p: &Provider, body: &str, timeout: Duration) -> Result<Vec<u8>, Fail>;
    /// The titles of the windows open now (the gate masks them).
    fn window_titles(&self) -> Vec<Title>;
}

/// An open window: its title, and its own app's names (the only title text the gate lets out).
#[derive(Debug, Clone)]
pub struct Title {
    pub text: String,
    pub app: Vec<String>,
}

/// A process's app names; the caller passes `glass_sys::app_names::known`.
pub type AppNames = fn(u32) -> Vec<String>;

pub(crate) const LIMIT: usize = 256 * 1024;

/// Why one provider gave nothing usable (never a body or a key).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NoKey,
    RateLimit,
    KeyRejected,
    Offline,
    Status(u16),
    /// Empty, cut off, blocked, or not the JSON asked for.
    BadAnswer,
}
impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKey => f.write_str("no key"),
            Self::RateLimit => f.write_str("rate limit"),
            Self::KeyRejected => f.write_str("key rejected"),
            Self::Offline => f.write_str("offline or too slow"),
            Self::Status(c) => write!(f, "error {c}"),
            Self::BadAnswer => f.write_str("no usable answer"),
        }
    }
}

/// No answer: the caller uses its rule-based one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No provider to ask: no key saved, or every one that suits is cooling down, over its
    /// daily budget or too small for the request.
    NoProvider,
    /// Today's overall cap is used up.
    DailyCap,
    /// Each provider tried, and why it failed.
    Failed(Vec<(&'static str, Problem)>),
}

pub struct Request<'a> {
    pub task: Task,
    pub system: &'a str,
    pub user: &'a str,
    /// The answer must be JSON matching this schema (Gemini's OpenAPI subset). `'static` so it
    /// can only be a constant in code, never data that skipped the gate.
    pub schema: Option<&'static str>,
    pub max_tokens: u32,
    /// For the whole request, every provider tried included.
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Untrusted text (JSON when a schema was given).
    pub text: String,
    /// The provider's name, to show as "answered by".
    pub provider: &'static str,
}

/// xorshift64: plenty for picking providers and spreading checks.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    pub fn from_clock() -> Self {
        let n = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64);
        Self::new(n ^ (u64::from(std::process::id()) << 32))
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// 0..n (0 when n is 0).
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next_u64() % n }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn utc_day() -> u64 {
    unix_now() / 86400
}

/// What `Ai::usage` saves and `Ai::restore` takes back (the app stores it; FRIDAY keeps its own
/// count in %LOCALAPPDATA%\GlassV2\Friday\cloud-day.txt, a separate budget).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    /// The UTC day (days since 1970) the counts are for.
    pub day: u64,
    pub total: u32,
    /// Per provider, in `PROVIDERS` order.
    pub used: Vec<u32>,
    /// Unix seconds each provider is left alone until; 0 = not cooling down.
    pub cool_until: Vec<u64>,
}

pub struct Ai<N> {
    pub net: N,
    pub rng: Rng,
    /// Requests per day for each provider (same order as `PROVIDERS`) and for all of them.
    pub daily: Vec<u32>,
    pub daily_cap: u32,
    // Kept across restarts by the app through `usage` / `restore`.
    cool: Vec<Option<Instant>>,
    used: Vec<u32>,
    total: u32,
    day: u64,
    today: fn() -> u64,
}

#[cfg(windows)]
impl Ai<Live> {
    /// The real one: Credential Manager keys, WinHTTP, random seed from the clock.
    pub fn live(apps: AppNames) -> Self {
        Self::new(Live(apps), Rng::from_clock())
    }
}

impl<N: Net> Ai<N> {
    pub fn new(net: N, rng: Rng) -> Self {
        let n = PROVIDERS.len();
        Self {
            net,
            rng,
            daily: PROVIDERS.iter().map(|p| p.daily).collect(),
            daily_cap: DAILY_CAP,
            cool: vec![None; n],
            used: vec![0; n],
            total: 0,
            day: utc_day(),
            today: utc_day,
        }
    }

    /// Today's counts and the cool-downs still running, to save across restarts.
    pub fn usage(&self) -> Usage {
        let (now, unix) = (Instant::now(), unix_now());
        Usage {
            day: self.day,
            total: self.total,
            used: self.used.clone(),
            cool_until: self
                .cool
                .iter()
                .map(|c| {
                    c.filter(|t| *t > now)
                        .map_or(0, |t| unix + (t - now).as_secs())
                })
                .collect(),
        }
    }

    /// Takes back what `usage` saved: counts only if they are today's, cool-downs still running.
    pub fn restore(&mut self, u: &Usage) {
        let (now, unix) = (Instant::now(), unix_now());
        self.day = (self.today)();
        if u.day == self.day {
            self.total = u.total;
            for (mine, &n) in self.used.iter_mut().zip(&u.used) {
                *mine = n;
            }
        }
        for (mine, &t) in self.cool.iter_mut().zip(&u.cool_until) {
            if t > unix {
                *mine = Some(now + Duration::from_secs(t - unix));
            }
        }
    }

    /// Requests sent today, all providers.
    pub fn used_today(&self) -> u32 {
        if (self.today)() == self.day {
            self.total
        } else {
            0
        }
    }

    /// Is any provider's key saved?
    pub fn ready(&self) -> bool {
        PROVIDERS.iter().any(|p| self.net.has_key(p))
    }

    /// Asks one provider after another until one answers or `req.timeout` runs out.
    /// Blocks: call it off the UI thread.
    pub fn ask(&mut self, req: &Request) -> Result<Answer, Error> {
        let begun = Instant::now();
        let today = (self.today)();
        if today != self.day {
            (self.day, self.total) = (today, 0);
            self.used.fill(0);
        }
        let titles = self.net.window_titles();
        // The originals of the `<window N>` tokens, only in memory, to restore the answer.
        let mut windows = Vec::new();
        let system = gate::mask(req.system, &titles, &mut windows);
        let user = gate::mask(req.user, &titles, &mut windows);
        // About 4 characters a token.
        let prompt = (system.chars().count() + user.chars().count()) / 4;
        let mut tried: Vec<(usize, Problem)> = Vec::new();
        loop {
            let left = req.timeout.saturating_sub(begun.elapsed());
            if left.is_zero() {
                break;
            }
            if self.total >= self.daily_cap {
                if tried.is_empty() {
                    return Err(Error::DailyCap);
                }
                break;
            }
            let now = Instant::now();
            let eligible: Vec<(usize, u64)> = PROVIDERS
                .iter()
                .enumerate()
                .filter(|&(i, p)| {
                    p.weights[req.task as usize] > 0
                        && !tried.iter().any(|t| t.0 == i)
                        && self.cool[i].is_none_or(|t| now >= t)
                        && self.used[i] < self.daily[i]
                        && (p.max_input == 0 || prompt + out_tokens(p, req) <= p.max_input)
                        && self.net.has_key(p)
                })
                .map(|(i, p)| (i, u64::from(p.weights[req.task as usize])))
                .collect();
            let Some(i) = pick(&eligible, &mut self.rng) else {
                break;
            };
            let p = &PROVIDERS[i];
            // Leave time for a fallback unless this is the last one.
            let budget = if eligible.len() == 1 {
                left
            } else {
                left.min(req.timeout / 2)
            };
            self.used[i] += 1;
            self.total += 1;
            let body = body(p, &system, &user, req);
            let reply = self.net.post(p, &body, budget);
            let unsent = matches!(reply, Err(Fail::Offline));
            let problem = match reply {
                Ok(data) => match parse(p, &data, req.schema.is_some()) {
                    Some(text) => {
                        return Ok(Answer {
                            text: restore(&text, &windows),
                            provider: p.name,
                        });
                    }
                    None => Problem::BadAnswer,
                },
                Err(f) => problem(p, f),
            };
            // Never left the PC: not part of the day (the cool-down still paces retries).
            if unsent {
                self.used[i] -= 1;
                self.total -= 1;
            }
            if let Some(c) = cool_down(problem) {
                self.cool[i] = Some(now + c);
            }
            tried.push((i, problem));
        }
        if tried.is_empty() {
            return Err(Error::NoProvider);
        }
        Err(Error::Failed(
            tried
                .into_iter()
                .map(|(i, p)| (PROVIDERS[i].name, p))
                .collect(),
        ))
    }
}

/// `gate::restore` on the answer; in JSON, on each string (a name may need escaping there).
fn restore(text: &str, windows: &[String]) -> String {
    fn walk(v: &mut Value, w: &[String]) {
        match v {
            Value::String(s) => *s = gate::restore(s, w),
            Value::Array(a) => a.iter_mut().for_each(|v| walk(v, w)),
            Value::Object(o) => o.values_mut().for_each(|v| walk(v, w)),
            _ => {}
        }
    }
    match serde_json::from_str::<Value>(text) {
        Ok(mut v) if v.is_object() || v.is_array() => {
            walk(&mut v, windows);
            v.to_string()
        }
        _ => gate::restore(text, windows),
    }
}

/// Weighted random choice; None when nothing is eligible.
fn pick(eligible: &[(usize, u64)], rng: &mut Rng) -> Option<usize> {
    let mut r = rng.below(eligible.iter().map(|e| e.1).sum());
    for &(i, w) in eligible {
        if r < w {
            return Some(i);
        }
        r -= w;
    }
    None
}

/// Reasoning models (gpt-oss, Nemotron) spend part of max_tokens thinking.
fn out_tokens(p: &Provider, req: &Request) -> usize {
    req.max_tokens as usize + if p.format == Format::OpenAi { 1024 } else { 0 }
}

fn problem(p: &Provider, f: Fail) -> Problem {
    match f {
        Fail::NoKey => Problem::NoKey,
        Fail::Offline | Fail::Late => Problem::Offline,
        Fail::Status(429) => Problem::RateLimit,
        Fail::Status(401 | 403) => Problem::KeyRejected,
        // Gemini answers a bad key with 400.
        Fail::Status(400) if p.format == Format::Gemini => Problem::KeyRejected,
        Fail::Status(c) => Problem::Status(c),
    }
}

/// How long a provider is left alone after a failure.
fn cool_down(p: Problem) -> Option<Duration> {
    let min = |m: u64| Some(Duration::from_secs(m * 60));
    match p {
        Problem::RateLimit => min(30),
        Problem::NoKey | Problem::KeyRejected => min(6 * 60),
        Problem::Offline | Problem::Status(500..) => min(2),
        Problem::Status(_) => min(60),
        Problem::BadAnswer => None,
    }
}

fn body(p: &Provider, system: &str, user: &str, req: &Request) -> String {
    let schema: Option<Value> = req.schema.and_then(|s| serde_json::from_str(s).ok());
    let temperature = if req.schema.is_some() { 0.2 } else { 0.7 };
    match p.format {
        Format::Gemini => {
            let mut cfg = json!({"maxOutputTokens": req.max_tokens, "temperature": temperature});
            if req.schema.is_some() {
                cfg["responseMimeType"] = "application/json".into();
                if let Some(s) = schema {
                    cfg["responseSchema"] = s;
                }
            }
            json!({
                "systemInstruction": {"parts": [{"text": system}]},
                "contents": [{"role": "user", "parts": [{"text": user}]}],
                "generationConfig": cfg,
            })
        }
        Format::OpenAi => {
            let system = match req.schema {
                Some(s) => format!(
                    "{system}\n\nReply with only a JSON value matching this schema, no other text: {s}"
                ),
                None => system.to_owned(),
            };
            let mut b = json!({
                "model": p.model,
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user},
                ],
                "max_tokens": out_tokens(p, req),
                "temperature": temperature,
            });
            if req.schema.is_some() && p.json_mode {
                b["response_format"] = json!({"type": "json_object"});
            }
            b
        }
    }
    .to_string()
}

/// The answer text, or None. With `json`, the JSON object or array in it (fences and stray
/// prose dropped), which must parse.
fn parse(p: &Provider, data: &[u8], json: bool) -> Option<String> {
    if data.len() > LIMIT {
        return None;
    }
    let v: Value = serde_json::from_slice(data).ok()?;
    let text: String = match p.format {
        Format::Gemini => v["candidates"][0]["content"]["parts"]
            .as_array()?
            .iter()
            .filter(|part| part["thought"] != true)
            .filter_map(|part| part["text"].as_str())
            .collect(),
        Format::OpenAi => v["choices"][0]["message"]["content"].as_str()?.to_owned(),
    };
    // Some models put their reasoning first.
    let text = text
        .rsplit_once("</think>")
        .map_or(&*text, |(_, a)| a)
        .trim();
    if !json {
        return (!text.is_empty()).then(|| text.to_owned());
    }
    let (a, b) = (text.find(['{', '['])?, text.rfind(['}', ']'])?);
    let j = text.get(a..=b)?;
    serde_json::from_str::<Value>(j).ok()?;
    Some(j.to_owned())
}

#[cfg(test)]
mod tests;
