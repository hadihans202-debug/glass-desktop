//! Route to an owner-started Soloist. The documented CLI requires an API
//! key in argv, so Glass never starts the daemon or handles that key.
use super::Device;
use std::{io::Read, path::Path, sync::Mutex};

const NAME: &str = "Glass receiver";
static ROUTE: Mutex<Option<(String, String)>> = Mutex::new(None);
static OPERATION: Mutex<()> = Mutex::new(());
const BUSY: &str = "Transfer in progress";

/// Worker only. A PID file by itself can outlive the receiver.
pub fn running() -> bool {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let Ok(file) = std::fs::File::open(Path::new(&root).join(r"soloist\data\soloist.pid")) else {
        return false;
    };
    let mut pid = String::new();
    if file.take(32).read_to_string(&mut pid).is_err() || pid.len() == 32 {
        return false;
    }
    pid.trim()
        .parse::<u32>()
        .ok()
        .and_then(|id| crate::desktop::process_file(id).ok())
        .is_some_and(|path| {
            Path::new(&path)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("soloist.exe"))
        })
}

/// An accepted handoff from Glass with a remembered return destination.
pub fn active() -> bool {
    ROUTE.lock().is_ok_and(|route| route.is_some())
}

// shortcut: Connect does not expose the local PID. Require a unique receiver
// name and pin the ID on handoff until Soloist publishes a local device ID.
fn receiver(devices: &[Device]) -> Result<&Device, &'static str> {
    let mut found = devices.iter().filter(|d| d.name == NAME);
    let target = found.next().ok_or("Pair Glass receiver in Spotify")?;
    if found.next().is_some() {
        return Err("Multiple Glass receivers");
    }
    if target.id.is_empty() {
        return Err("Receiver unavailable");
    }
    Ok(target)
}

pub fn start() -> Result<(), &'static str> {
    let _guard = OPERATION.try_lock().map_err(|_| BUSY)?;
    if !running() {
        return Err("Start Soloist as Glass receiver");
    }
    let devices = super::devices()?;
    let target = receiver(&devices)?;
    if target.active {
        return Err("Receiver already selected");
    }
    let from = devices
        .iter()
        .find(|d| d.active && !d.id.is_empty() && d.id != target.id)
        .ok_or("Select a Spotify output first")?;
    super::transfer(&target.id)?;
    *ROUTE.lock().map_err(|_| BUSY)? = Some((target.id.clone(), from.id.clone()));
    Ok(())
}

fn can_return(devices: &[Device], target: &str, from: &str) -> bool {
    receiver(devices).is_ok_and(|d| d.id == target && d.active)
        && devices.iter().any(|d| d.id == from && !d.active)
}

pub fn stop() -> Result<(), &'static str> {
    let _guard = OPERATION.try_lock().map_err(|_| BUSY)?;
    let (target, from) = ROUTE
        .lock()
        .map_err(|_| BUSY)?
        .clone()
        .ok_or("Choose an output in Devices")?;
    let devices = super::devices()?;
    if !can_return(&devices, &target, &from) {
        *ROUTE.lock().map_err(|_| BUSY)? = None;
        return Err("Output changed. Check Devices");
    }
    super::transfer(&from)?;
    *ROUTE.lock().map_err(|_| BUSY)? = None;
    Ok(())
}

#[test]
fn soloist_requires_unique_receiver_and_original_route() {
    let device = |id: &str, name: &str, active| Device {
        id: id.into(),
        name: name.into(),
        active,
    };
    let mut list = vec![device("a", NAME, true), device("b", "Laptop", false)];
    assert!(can_return(&list, "a", "b"));
    assert!(!can_return(&list, "c", "b"));
    assert!(!can_return(&list, "a", "c"));
    list[0].active = false;
    assert!(!can_return(&list, "a", "b"));
    list.push(device("c", NAME, true));
    assert!(receiver(&list).is_err());
    assert!(receiver(&[]).is_err());
}
