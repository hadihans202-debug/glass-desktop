//! A scripted `ai::Net` for tests: never touches the network; records every body sent.
use ai::{Fail, Format, Net, Provider, Title};
use std::time::Duration;

pub struct Fake {
    pub key: bool,
    /// Answer texts (wrapped in each provider's own reply shape), or failures, in order.
    pub replies: Vec<Result<String, Fail>>,
    pub sent: Vec<String>,
    /// The windows "open" now (the gate masks them).
    pub titles: Vec<Title>,
}
impl Fake {
    pub fn new(replies: Vec<Result<String, Fail>>) -> Self {
        Self {
            key: true,
            replies,
            sent: Vec::new(),
            titles: Vec::new(),
        }
    }
}
impl Net for Fake {
    fn has_key(&self, _: &Provider) -> bool {
        self.key
    }
    fn post(&mut self, p: &Provider, body: &str, _: Duration) -> Result<Vec<u8>, Fail> {
        self.sent.push(body.into());
        if self.replies.is_empty() {
            return Err(Fail::Offline);
        }
        let text = self.replies.remove(0)?;
        let v = match p.format {
            Format::Gemini => {
                serde_json::json!({"candidates":[{"content":{"parts":[{"text": text}]}}]})
            }
            Format::OpenAi => serde_json::json!({"choices":[{"message":{"content": text}}]}),
        };
        Ok(v.to_string().into_bytes())
    }
    fn window_titles(&self) -> Vec<Title> {
        self.titles.clone()
    }
}

pub fn title(text: &str, app: &str) -> Title {
    Title {
        text: text.into(),
        app: vec![app.into()],
    }
}

/// A cloud layer over `Fake` with a fixed seed.
pub fn cloud(replies: Vec<Result<String, Fail>>) -> ai::Ai<Fake> {
    ai::Ai::new(Fake::new(replies), ai::Rng::new(7))
}
