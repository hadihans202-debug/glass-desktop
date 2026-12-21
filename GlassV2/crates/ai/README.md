# ai

One cloud AI layer for Glass V2 apps (ModePicker now, FRIDAY later). No local models.

- **Providers** (`PROVIDERS`): Gemini Flash (`gemini-flash-latest`, native API with response schema), Groq,
  OpenRouter, NVIDIA, AxForge, Cohere (OpenAI-compatible `/chat/completions`). Each has a fixed host and path, a
  free-tier-safe daily budget and a weight per `Task`.
- **Keys**: Windows Credential Manager only, FRIDAY's names, so a key saved once works in both apps:
  `Glass FRIDAY/<id>` (`gemini`, `groq`, `openrouter`, `nvidia`, `axforge`, `cohere`); Gemini also reads ModePicker's
  `ModePicker Gemini`. UTF-8 (ModePicker) and UTF-16 (FRIDAY) blobs are both read; a key goes only into a header.
- **Routing** (`Ai::ask`): weighted random pick among providers that have a key, suit the task, fit the request, are
  within their daily budget and not cooling down (429: 30 min, bad key: 6 h, offline/5xx: 2 min). On failure the
  next one is tried; each try gets at most half the time limit unless it is the last. Overall cap `DAILY_CAP` (150).
- **Privacy gate** (`gate::clean`, run inside `ask` on every text): masks secrets and the titles of open windows;
  keeps what the owner allowed (app, file and folder names and paths, account, Wi-Fi and Bluetooth names, specs).
- **Schedule** (`schedule`): major events ask at once (bursts within 5 s become one more request), timed checks at a
  random 20-60 min, skipped when the `fingerprint` hasn't changed.

## For ModePicker (integration note)

Add `ai = { path = "../ai" }`. On a worker thread:

```rust
let mut cloud = ai::Ai::live();                 // keep one for the app's life (cool-downs, budgets)
let mut rng = ai::Rng::from_clock();
let mut sched = ai::schedule::Schedule::new(Instant::now(), &mut rng);

// On an event (Event::Unplugged, GameStarted, BatteryLow, DriveLow, Hot, WifiDropped, AskTapped, ...):
let fp = ai::schedule::fingerprint(&snapshot);  // Snapshot { on_ac, battery_pct, game, top_apps, drive_free_pct, hottest_c }
if let Some(why) = sched.event(Instant::now(), event, fp, &mut rng) { /* ask */ }
// At sched.wake_at():
if let Some(why) = sched.poll(Instant::now(), fp, &mut rng) { /* ask */ }

// Ask:
match cloud.ask(&ai::Request { task: ai::Task::Plan, system, user, schema: Some(PLAN_SCHEMA),
                              max_tokens: 700, timeout: Duration::from_secs(20) }) {
    Ok(a) => { /* a.text is untrusted JSON; a.provider is "answered by" */ }
    Err(_) => { sched.failed(); /* rule-based answer, quietly */ }
}
```

- `schema` must be a `&'static str` constant (Gemini's OpenAPI subset, as the planner's schemas already are).
- Never put window titles into prompts: the gate masks the open ones, but can't know closed ones.
- `cloud.ready()` = some key is saved. `cloud.daily[i]` / `cloud.daily_cap` change the budgets.
- Later: `planner::scrub` can drop its secret matchers and call `ai::gate::clean`; the planner's own Gemini path
  (`ask_search` with Google Search) stays in ModePicker, since only Gemini offers that tool.
