//! Blocking Spotify Web API operations. Call only on the player worker.
//! No account, device, or listening data is logged or persisted here.
use serde_json::{Value, json};
pub mod auth;
pub mod soloist;

type Reply<T> = Result<T, &'static str>;
const INVALID: &str = "Unexpected Spotify response";
const QUEUE: &str = "/me/player/queue";

#[derive(Clone)]
pub struct Track {
    pub name: String,
    pub artist: String,
    pub uri: String,
    /// UTC Unix milliseconds for recent plays, zero for upcoming tracks.
    pub played_ms: u64,
}

#[derive(Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub active: bool,
}

fn spotify_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn track_uri(uri: &str) -> bool {
    uri.strip_prefix("spotify:track:").is_some_and(spotify_id)
}

fn track(item: &Value, played_ms: u64) -> Option<Track> {
    let uri = item["uri"].as_str()?;
    let name = item["name"].as_str()?.trim();
    if name.is_empty() || !track_uri(uri) || item["is_playable"] == false {
        return None;
    }
    Some(Track {
        name: name.into(),
        artist: item["artists"]
            .as_array()?
            .iter()
            .filter_map(|a| a["name"].as_str())
            .collect::<Vec<_>>()
            .join(", "),
        uri: uri.into(),
        played_ms,
    })
}

fn list<'a>(reply: &'a Value, key: &str) -> Reply<&'a [Value]> {
    reply[key].as_array().map(Vec::as_slice).ok_or(INVALID)
}

pub fn queue() -> Reply<Vec<Track>> {
    let response = auth::request("GET", QUEUE, None)?;
    Ok(list(&response, "queue")?
        .iter()
        .filter_map(|v| track(v, 0))
        .collect())
}

// Spotify emits UTC ISO timestamps with optional fractional seconds.
fn played_ms(stamp: &str) -> Option<u64> {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::SystemTimeToFileTime,
    };
    let stamp = stamp.strip_suffix('Z')?;
    let (base, fraction) = stamp.split_once('.').unwrap_or((stamp, ""));
    if !base.is_ascii() || base.len() != 19 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut fields = base.split(['-', 'T', ':']).map(|s| s.parse::<u16>().ok());
    let date = SYSTEMTIME {
        wYear: fields.next()??,
        wMonth: fields.next()??,
        wDay: fields.next()??,
        wHour: fields.next()??,
        wMinute: fields.next()??,
        wSecond: fields.next()??,
        wMilliseconds: fraction
            .bytes()
            .zip([100, 10, 1])
            .map(|(b, m)| u16::from(b - b'0') * m)
            .sum(),
        ..Default::default()
    };
    let mut f = FILETIME::default();
    // SAFETY: the OS validates the UTC fields. Both structures live through the call.
    unsafe { SystemTimeToFileTime(&date, &mut f).ok()? };
    let ticks = u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime);
    (ticks / 10_000).checked_sub(11_644_473_600_000)
}

pub fn recent() -> Reply<Vec<Track>> {
    let response = auth::request("GET", "/me/player/recently-played?limit=50", None)?;
    Ok(list(&response, "items")?
        .iter()
        .filter_map(|play| track(&play["track"], played_ms(play["played_at"].as_str()?)?))
        .collect())
}

fn valid_device(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.bytes().all(|b| b.is_ascii_graphic())
}

fn device(item: &Value) -> Option<Device> {
    let id = item["id"].as_str()?;
    let name = item["name"].as_str()?.trim();
    if !valid_device(id) || name.is_empty() || item["is_restricted"] == true {
        return None;
    }
    Some(Device {
        id: id.into(),
        name: name.into(),
        active: item["is_active"].as_bool()?,
    })
}

pub fn devices() -> Reply<Vec<Device>> {
    let response = auth::request("GET", "/me/player/devices", None)?;
    Ok(list(&response, "devices")?
        .iter()
        .filter_map(device)
        .collect())
}

pub fn transfer(id: &str) -> Reply<()> {
    if !valid_device(id) {
        return Err("Select a device again");
    }
    // Spotify preserves pause/play when the optional play field is absent.
    auth::request("PUT", "/me/player", Some(&json!({"device_ids":[id]})))?;
    Ok(())
}

/// Plays these tracks now, from the first (an Up next row and what follows it).
pub fn play(uris: &[String]) -> Reply<()> {
    let body = play_body(uris)?;
    auth::request("PUT", "/me/player/play", Some(&body)).map_err(no_player)?;
    Ok(())
}
/// The offset keeps shuffle from starting on another song of the list.
fn play_body(uris: &[String]) -> Reply<Value> {
    if uris.is_empty() || !uris.iter().all(|u| track_uri(u)) {
        return Err("Choose a Spotify track");
    }
    Ok(json!({"uris": uris, "offset": {"position": 0}}))
}
fn no_player(e: &'static str) -> &'static str {
    if e == "Spotify device or item unavailable" {
        "Press play in Spotify first"
    } else {
        e
    }
}
#[test]
fn a_picked_song_plays_from_the_top_of_the_sent_list() {
    let uri = format!("spotify:track:{}", "a".repeat(22));
    assert_eq!(
        play_body(std::slice::from_ref(&uri)),
        Ok(json!({"uris": [uri], "offset": {"position": 0}}))
    );
    assert_eq!(play_body(&[]), Err("Choose a Spotify track"));
    assert_eq!(play_body(&["x".into()]), Err("Choose a Spotify track"));
    assert_eq!(
        no_player("Spotify device or item unavailable"),
        "Press play in Spotify first"
    );
    assert_eq!(no_player("other"), "other");
}

pub fn add(uri: &str) -> Reply<()> {
    if !track_uri(uri) {
        return Err("Choose a Spotify track");
    }
    let path = format!("{QUEUE}?uri={}", uri.replace(':', "%3A"));
    auth::request("POST", &path, None)?;
    Ok(())
}

pub fn save_current() -> Reply<()> {
    let player = auth::request("GET", "/me/player/currently-playing", None)?;
    let uri = player["item"]["uri"]
        .as_str()
        .filter(|s| track_uri(s))
        .ok_or("Play a Spotify track first")?;
    auth::request(
        "PUT",
        &format!("/me/library?uris={}", uri.replace(':', "%3A")),
        None,
    )?;
    Ok(())
}

// A private request alone cannot prove the server created a private list.
// Never add listening history to a public or unconfirmed destination.
fn private_destination(created: &Value) -> Reply<&str> {
    if created["public"].as_bool() != Some(false) {
        return Err("Playlist created. Privacy unconfirmed. No tracks added");
    }
    created["id"]
        .as_str()
        .filter(|id| spotify_id(id))
        .ok_or("Check Spotify before retrying")
}

pub fn snapshot(name: &str, top: bool) -> Reply<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err("Choose a short playlist name");
    }
    let (path, key) = if top {
        ("/me/top/tracks?limit=20&time_range=short_term", "items")
    } else {
        (QUEUE, "queue")
    };
    let response = auth::request("GET", path, None)?;
    // Preserve repeated tracks and ordering. No request creates a playlist until the source is valid.
    let uris: Vec<_> = list(&response, key)?
        .iter()
        .filter_map(|v| track(v, 0).map(|t| t.uri))
        .collect();
    if uris.is_empty() {
        return Err("No tracks to save");
    }
    if uris.len() > 100 {
        return Err("Queue exceeds 100 tracks");
    }
    let created = auth::request(
        "POST",
        "/me/playlists",
        Some(&json!({"name":name,"public":false})),
    )?;
    let id = private_destination(&created)?;
    // Do not blindly retry the creation if the second write fails.
    auth::request(
        "POST",
        &format!("/playlists/{id}/items"),
        Some(&json!({"uris":uris})),
    )
    .map_err(|_| "Playlist created. Check tracks in Spotify")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spotify_snapshot_requires_explicit_private_confirmation() {
        let id = "1234567890123456789012";
        assert_eq!(
            private_destination(&json!({"id":id,"public":false})),
            Ok(id)
        );
        for public in [json!(true), json!(null), json!("false")] {
            assert!(private_destination(&json!({"id":id,"public":public})).is_err());
        }
        assert!(private_destination(&json!({"id":id})).is_err());
        assert!(private_destination(&json!({"public":false})).is_err());
    }

    #[test]
    fn spotify_recent_utc_dates_are_not_local_or_rounded() {
        assert_eq!(played_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            played_ms("2024-01-01T00:00:00.125Z"),
            Some(1_704_067_200_125)
        );
        assert_eq!(played_ms("2024-02-31T00:00:00Z"), None);
        assert_eq!(played_ms("2024-01-01T00:00:00"), None);
    }
    #[test]
    fn spotify_skips_unavailable_items_and_bad_identifiers() {
        let mut item = json!({"name":"A","uri":"spotify:track:0123456789abcdefghijkl","artists":[{"name":"A"},{"name":"B"}]});
        assert!(track(&item, 30).is_some_and(|t| t.artist == "A, B" && t.played_ms == 30));
        item["is_playable"] = json!(false);
        assert!(track(&item, 30).is_none());
        assert!(!track_uri("spotify:episode:0123456789abcdefghijkl"));
        assert!(!track_uri("spotify:track:0123456789abcdefghij&x"));
        assert!(list(&Value::Null, "queue").is_err());
    }
    #[test]
    fn spotify_restricted_or_missing_devices_excluded() {
        let mut v = json!({"id":"device","name":"A","is_active":true,"is_restricted":false});
        assert!(device(&v).is_some_and(|d| d.active));
        v["is_restricted"] = json!(true);
        assert!(device(&v).is_none());
        v["is_restricted"] = json!(false);
        v["id"] = Value::Null;
        assert!(device(&v).is_none());
    }
}
