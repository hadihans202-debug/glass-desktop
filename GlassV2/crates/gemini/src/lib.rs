#![forbid(unsafe_code)]
//! Only approved categories can cross the process boundary. No free-form device data.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Topic {
    Battery,
    Audio,
    Display,
    Performance,
    Network,
}
impl Topic {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "battery" => Some(Self::Battery),
            "audio" => Some(Self::Audio),
            "display" => Some(Self::Display),
            "performance" => Some(Self::Performance),
            "network" => Some(Self::Network),
            _ => None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Battery => "battery",
            Self::Audio => "audio",
            Self::Display => "display",
            Self::Performance => "performance",
            Self::Network => "network",
        }
    }
}
/// The transport authenticates this fixed-origin POST outside the logic crate.
/// Responses are untrusted text. No operation or command is executed here.
pub trait Transport {
    type Error;
    type Body: std::io::Read;
    fn post(&mut self, endpoint: &str, json: &str) -> Result<Self::Body, Self::Error>;
}
#[derive(Debug, PartialEq)]
pub enum Error<E> {
    Consent,
    UnknownTopic,
    TooLarge,
    InvalidResponse,
    Transport(E),
}
pub fn advise<T: Transport>(
    client: &mut T,
    approved: bool,
    raw: &str,
) -> Result<String, Error<T::Error>> {
    if !approved {
        return Err(Error::Consent);
    }
    let topic = Topic::parse(raw).ok_or(Error::UnknownTopic)?;
    let body = format!(
        r#"{{"contents":[{{"parts":[{{"text":"Suggest non-destructive checks for a Windows {} problem."}}]}}]}}"#,
        topic.label()
    );
    let response=client.post("https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent",&body).map_err(Error::Transport)?;
    bounded(response)
}
fn bounded<E>(response: impl std::io::Read) -> Result<String, Error<E>> {
    use std::io::Read;
    let mut data = Vec::new();
    response
        .take(65537)
        .read_to_end(&mut data)
        .map_err(|_| Error::InvalidResponse)?;
    if data.len() > 65536 {
        return Err(Error::TooLarge);
    }
    String::from_utf8(data).map_err(|_| Error::InvalidResponse)
}
#[test]
fn rejects_private_fields() {
    struct Mock(u32);
    impl Transport for Mock {
        type Error = ();
        type Body = &'static [u8];
        fn post(&mut self, url: &str, data: &str) -> Result<Self::Body, ()> {
            assert!(url.starts_with("https://generativelanguage.googleapis.com/"));
            assert!(data.contains("battery"));
            self.0 += 1;
            Ok(b"{}")
        }
    }
    let mut client = Mock(0);
    for value in [
        "token",
        "a@example.invalid",
        "secret",
        "serial",
        "192.0.2.1",
        "wifi name",
        "battery\nother",
        "account",
        "01:02:03:04:05:06",
        "recovery key",
        "product key",
    ] {
        assert_eq!(advise(&mut client, true, value), Err(Error::UnknownTopic));
    }
    assert_eq!(advise(&mut client, false, "battery"), Err(Error::Consent));
    assert_eq!(client.0, 0);
    assert!(advise(&mut client, true, "Battery").is_ok());
    assert_eq!(client.0, 1);
}

#[test]
fn cap_stream() {
    use std::io::{Cursor, Read};
    let mut big = Cursor::new(vec![b'a'; 200000]);
    assert_eq!(bounded::<()>(&mut big), Err(Error::TooLarge));
    assert_eq!(big.position(), 65537);
    for n in [65535, 65536] {
        assert_eq!(
            bounded::<()>(std::io::repeat(b'a').take(n))
                .expect("valid")
                .len(),
            n as usize
        );
    }
}
