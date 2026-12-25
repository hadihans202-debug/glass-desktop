//! Fakes only: no network, no Credential Manager.
use super::*;
use std::collections::HashMap;

/// One scripted transport for every provider: replies per provider id (when a script runs
/// out, `ok` decides between a good answer and "offline"); records what was sent.
struct Fake {
    keys: Vec<&'static str>,
    replies: HashMap<&'static str, Vec<Result<String, Fail>>>,
    ok: bool,
    sent: Vec<(&'static str, String, Duration)>,
    titles: Vec<Title>,
}
impl Fake {
    fn new(keys: &[&'static str]) -> Self {
        Self {
            keys: keys.to_vec(),
            replies: HashMap::new(),
            ok: true,
            sent: Vec::new(),
            titles: Vec::new(),
        }
    }
    fn count(&self, id: &str) -> usize {
        self.sent.iter().filter(|s| s.0 == id).count()
    }
}
impl Net for Fake {
    fn has_key(&self, p: &Provider) -> bool {
        self.keys.contains(&p.id)
    }
    fn post(&mut self, p: &Provider, body: &str, timeout: Duration) -> Result<Vec<u8>, Fail> {
        assert!(self.has_key(p), "posted to {} without a key", p.id);
        self.sent.push((p.id, body.into(), timeout));
        let script = self.replies.entry(p.id).or_default();
        let r = if script.is_empty() {
            if self.ok {
                Ok(reply(p, "ok"))
            } else {
                Err(Fail::Offline)
            }
        } else {
            script.remove(0)
        };
        r.map(String::into_bytes)
    }
    fn window_titles(&self) -> Vec<Title> {
        self.titles.clone()
    }
}

fn title(text: &str, app: &str) -> Title {
    Title {
        text: text.into(),
        app: vec![app.into()],
    }
}

/// A reply in the provider's own format.
fn reply(p: &Provider, text: &str) -> String {
    match p.format {
        Format::Gemini => json!({"candidates":[{"content":{"parts":[{"text":text}]}}]}),
        Format::OpenAi => json!({"choices":[{"message":{"role":"assistant","content":text}}]}),
    }
    .to_string()
}
fn by_id(id: &str) -> &'static Provider {
    PROVIDERS.iter().find(|p| p.id == id).expect("provider")
}
fn ai(f: Fake) -> Ai<Fake> {
    Ai::new(f, Rng::new(42))
}
fn req(task: Task) -> Request<'static> {
    Request {
        task,
        system: "You help with a Windows laptop.",
        user: "What now?",
        schema: None,
        max_tokens: 300,
        timeout: Duration::from_secs(20),
    }
}

#[test]
fn picks_at_random_among_keyed_providers_by_weight() {
    let mut a = ai(Fake::new(&["gemini", "groq", "nvidia"]));
    let mut seen: HashMap<&str, u32> = HashMap::new();
    for _ in 0..100 {
        let ans = a.ask(&req(Task::Chat)).expect("answer");
        *seen.entry(ans.provider).or_default() += 1;
    }
    assert_eq!(seen.len(), 3, "{seen:?}");
    // Chat weights: Groq 5, Gemini 3, NVIDIA 2.
    assert!(seen["Groq"] > seen["NVIDIA"], "{seen:?}");
    assert_eq!(a.net.sent.len(), 100);
}

#[test]
fn a_failing_provider_cools_down_and_the_next_one_answers() {
    let mut f = Fake::new(&["gemini", "groq"]);
    f.replies.insert("gemini", vec![Err(Fail::Status(429)); 5]);
    let mut a = ai(f);
    for _ in 0..20 {
        assert_eq!(a.ask(&req(Task::Plan)).map(|x| x.provider), Ok("Groq"));
    }
    assert_eq!(
        a.net.count("gemini"),
        1,
        "rate-limited Gemini was left alone"
    );
}

#[test]
fn nothing_to_ask_or_every_one_fails() {
    let mut a = ai(Fake::new(&[]));
    assert!(!a.ready());
    assert_eq!(a.ask(&req(Task::Chat)), Err(Error::NoProvider));
    assert!(a.net.sent.is_empty());

    let mut f = Fake::new(&["gemini", "groq", "cohere"]);
    f.ok = false;
    let mut a = ai(f);
    let Err(Error::Failed(tried)) = a.ask(&req(Task::Explain)) else {
        panic!("expected Failed");
    };
    let mut names: Vec<_> = tried.iter().map(|t| t.0).collect();
    names.sort();
    assert_eq!(names, ["Cohere", "Gemini", "Groq"]);
    assert!(tried.iter().all(|t| t.1 == Problem::Offline));
    // All cooling down now: nothing is sent.
    assert_eq!(a.ask(&req(Task::Explain)), Err(Error::NoProvider));
    assert_eq!(a.net.sent.len(), 3);
}

#[test]
fn every_status_is_told_honestly() {
    for (fail, want) in [
        (Fail::Status(429), Problem::RateLimit),
        (Fail::Status(401), Problem::KeyRejected),
        (Fail::Status(503), Problem::Status(503)),
        (Fail::Offline, Problem::Offline),
        (Fail::NoKey, Problem::NoKey),
    ] {
        let mut f = Fake::new(&["groq"]);
        f.replies.insert("groq", vec![Err(fail)]);
        assert_eq!(
            ai(f).ask(&req(Task::Chat)),
            Err(Error::Failed(vec![("Groq", want)]))
        );
    }
    assert_eq!(
        problem(by_id("gemini"), Fail::Status(400)),
        Problem::KeyRejected
    );
    assert_eq!(
        problem(by_id("groq"), Fail::Status(400)),
        Problem::Status(400)
    );
}

#[test]
fn daily_budgets_route_elsewhere_then_stop() {
    let mut a = ai(Fake::new(&["gemini", "groq"]));
    a.daily[0] = 1; // Gemini
    a.daily_cap = 4;
    for _ in 0..4 {
        assert!(a.ask(&req(Task::Summary)).is_ok());
    }
    assert!(a.net.count("gemini") <= 1 && a.net.count("groq") >= 3);
    assert_eq!(a.ask(&req(Task::Summary)), Err(Error::DailyCap));
    assert_eq!(a.net.sent.len(), 4);
    // A new day starts the counts again.
    a.today = || 1;
    assert!(a.ask(&req(Task::Summary)).is_ok());
}

#[test]
fn too_big_for_a_free_tier_skips_it() {
    let mut a = ai(Fake::new(&["groq"]));
    let big = "word ".repeat(6_000);
    let r = Request {
        user: &big,
        ..req(Task::Summary)
    };
    assert_eq!(a.ask(&r), Err(Error::NoProvider));
    assert!(a.net.sent.is_empty());
}

#[test]
fn each_try_leaves_time_for_a_fallback() {
    let mut f = Fake::new(&["gemini", "groq"]);
    f.ok = false;
    let mut a = ai(f);
    let _ = a.ask(&req(Task::Chat));
    let limits: Vec<Duration> = a.net.sent.iter().map(|s| s.2).collect();
    assert_eq!(limits.len(), 2);
    assert!(limits[0] <= Duration::from_secs(10), "{limits:?}");
    assert!(
        limits[1] > Duration::from_secs(19),
        "the last one gets what's left"
    );
}

#[test]
fn a_password_glued_to_a_prefix_is_still_a_password() {
    let mut a = ai(Fake::new(&["gemini"]));
    let r = Request {
        user: "PGPASSWORD=hunter2 DBPASSWD: hunter3",
        ..req(Task::Chat)
    };
    a.ask(&r).expect("answer");
    let body = &a.net.sent[0].1;
    assert!(
        !body.contains("hunter2") && !body.contains("hunter3"),
        "{body}"
    );
}

#[test]
fn only_a_request_that_never_left_is_off_the_daily_count() {
    for (fail, counted) in [(Fail::Offline, 0), (Fail::Late, 1)] {
        let mut f = Fake::new(&["gemini"]);
        f.replies.insert("gemini", vec![Err(fail)]);
        let mut a = ai(f);
        assert!(a.ask(&req(Task::Chat)).is_err());
        assert_eq!(a.used_today(), counted, "{fail:?}");
    }
}

#[test]
fn the_gate_runs_on_every_request() {
    let mut f = Fake::new(&[
        "gemini",
        "groq",
        "nvidia",
        "openrouter",
        "axforge",
        "cohere",
    ]);
    f.titles = vec![title("Secret plans.docx - Word", "Word")];
    let mut a = ai(f);
    for _ in 0..12 {
        let r = Request {
            system: "Account janedoe. password=hunter2",
            user: "Open: Secret plans.docx - Word. Mail jane@example.com. Word open 2 h. Wi-Fi CoffeeShop-Guest. \
                   C:\\Users\\janedoe\\Downloads\\setup.exe 512 MB. Key AIzaSyD4fakefakefakefakefakefakefake9Q",
            ..req(Task::Chat)
        };
        a.ask(&r).expect("answer");
    }
    for (id, body, _) in &a.net.sent {
        for leak in ["hunter2", "Secret plans", "jane@example.com", "AIzaSy"] {
            assert!(!body.contains(leak), "{id} got {leak}: {body}");
        }
        for kept in ["janedoe", "CoffeeShop-Guest", "setup.exe", "512 MB", "Word"] {
            assert!(body.contains(kept), "{id} lost {kept}");
        }
    }
}

const SCHEMA: &str = r#"{"type":"object","properties":{"mode":{"type":"string"}}}"#;

#[test]
fn bodies_follow_each_provider_format() {
    let r = Request {
        schema: Some(SCHEMA),
        ..req(Task::Plan)
    };
    let g: Value = serde_json::from_str(&body(by_id("gemini"), "s", "u", &r)).expect("json");
    assert_eq!(
        g["generationConfig"]["responseMimeType"],
        "application/json"
    );
    assert_eq!(g["generationConfig"]["responseSchema"]["type"], "object");
    assert_eq!(g["contents"][0]["parts"][0]["text"], "u");
    assert_eq!(g["systemInstruction"]["parts"][0]["text"], "s");

    let o: Value = serde_json::from_str(&body(by_id("groq"), "s", "u", &r)).expect("json");
    assert_eq!(o["model"], "openai/gpt-oss-120b");
    assert_eq!(o["response_format"]["type"], "json_object");
    assert!(
        o["messages"][0]["content"]
            .as_str()
            .is_some_and(|s| s.contains(SCHEMA))
    );
    assert_eq!(o["messages"][1]["content"], "u");
    assert_eq!(o["max_tokens"], 300 + 1024);

    let n: Value =
        serde_json::from_str(&body(by_id("nvidia"), "s", "u", &req(Task::Chat))).expect("json");
    assert!(n.get("response_format").is_none());
}

#[test]
fn replies_parse_per_format() {
    let gemini = by_id("gemini");
    let both = json!({"candidates":[{"content":{"parts":[{"text":"thinking...","thought":true},{"text":"{\"mode\":"},{"text":"\"Silent\"}"}]}}]});
    assert_eq!(
        parse(gemini, both.to_string().as_bytes(), true).as_deref(),
        Some(r#"{"mode":"Silent"}"#)
    );
    let blocked = json!({"promptFeedback":{"blockReason":"SAFETY"}});
    assert_eq!(parse(gemini, blocked.to_string().as_bytes(), false), None);

    let groq = by_id("groq");
    let fenced = reply(
        groq,
        "<think>hmm {x}</think>\n```json\n{\"mode\": \"Turbo\"}\n```",
    );
    assert_eq!(
        parse(groq, fenced.as_bytes(), true).as_deref(),
        Some("{\"mode\": \"Turbo\"}")
    );
    assert_eq!(
        parse(groq, reply(groq, " Plug in soon. ").as_bytes(), false).as_deref(),
        Some("Plug in soon.")
    );
    for bad in [
        reply(groq, "no json here"),
        reply(groq, "{broken"),
        reply(groq, ""),
        "not json".into(),
    ] {
        assert_eq!(parse(groq, bad.as_bytes(), true), None, "{bad}");
    }
    assert_eq!(parse(groq, &vec![b' '; LIMIT + 1], false), None);
}

#[test]
fn bad_json_falls_back_to_another_provider() {
    let mut f = Fake::new(&["gemini", "nvidia"]);
    f.replies.insert(
        "gemini",
        vec![
            Ok(reply(by_id("gemini"), "sorry")),
            Ok(reply(by_id("gemini"), "{}")),
        ],
    );
    f.replies.insert(
        "nvidia",
        vec![
            Ok(reply(by_id("nvidia"), "nope")),
            Ok(reply(by_id("nvidia"), "{}")),
        ],
    );
    let mut a = ai(f);
    let r = Request {
        schema: Some(SCHEMA),
        ..req(Task::Plan)
    };
    let Err(Error::Failed(mut tried)) = a.ask(&r) else {
        panic!("expected Failed");
    };
    tried.sort_by_key(|t| t.0);
    assert_eq!(
        tried,
        [
            ("Gemini", Problem::BadAnswer),
            ("NVIDIA", Problem::BadAnswer)
        ]
    );
    // A bad answer doesn't cool a provider down: the next ask gets a good one.
    assert!(a.ask(&r).is_ok());
}

#[test]
fn keys_use_fridays_names() {
    assert_eq!(
        key_targets("gemini"),
        ["ModePicker Gemini", "Glass FRIDAY/gemini"]
    );
    assert_eq!(key_targets("groq"), ["Glass FRIDAY/groq"]);
    let ids: Vec<_> = PROVIDERS.iter().map(|p| p.id).collect();
    assert_eq!(
        ids,
        [
            "gemini",
            "groq",
            "openrouter",
            "nvidia",
            "axforge",
            "cohere"
        ]
    );
    assert!(
        PROVIDERS
            .iter()
            .all(|p| p.weights.iter().any(|&w| w > 0) && p.daily > 0)
    );
}

#[test]
fn window_names_go_out_masked_and_come_back_restored_locally() {
    let mut f = Fake::new(&["gemini"]);
    f.titles = vec![title("Holiday \"clips\" - File Explorer", "File Explorer")];
    let answer = r#"{"say":"Holiday \"clips\" is big; <window 1> has a video, <window 7> too. <secret>","items":[{"title":"Clean <Window 1>"}]}"#;
    f.replies
        .insert("gemini", vec![Ok(reply(by_id("gemini"), answer))]);
    let mut a = ai(f);
    let mut r = req(Task::Cleanup);
    r.user = "Folder Holiday \"clips\" holds 4 GB.";
    r.schema = Some("{}");
    let got = a.ask(&r).expect("answer");
    let sent = &a.net.sent[0].1;
    assert!(
        sent.contains("<window 1>") && !sent.contains("Holiday"),
        "{sent}"
    );
    let v: Value = serde_json::from_str(&got.text).expect("still JSON");
    assert_eq!(
        v["say"],
        "Holiday \"clips\" is big; Holiday \"clips\" has a video, an open window too. (hidden)"
    );
    assert_eq!(v["items"][0]["title"], "Clean Holiday \"clips\"");
}

/// A try that never left the PC is not part of the day's budget.
#[test]
fn an_offline_try_does_not_use_up_the_day() {
    let mut f = Fake::new(&["groq"]);
    f.ok = false;
    let mut a = ai(f);
    assert!(a.ask(&req(Task::Chat)).is_err());
    assert_eq!(a.used_today(), 0);
    assert!(a.usage().used.iter().all(|&n| n == 0));
}
