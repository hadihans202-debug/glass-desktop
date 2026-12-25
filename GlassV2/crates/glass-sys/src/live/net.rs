//! VPN and mobile hotspot (V1 NetStatus). Windows' network-status event wakes the read; while
//! the hotspot is on its client count is read every 30 s (V1's rate: clients joining change
//! no address).
use super::{NET, Signal};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Networking::{
        Connectivity::{
            NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
        },
        NetworkOperators::{NetworkOperatorTetheringManager, TetheringOperationalState},
    },
    Win32::System::Registry::*,
    core::{HSTRING, PWSTR},
};

const VPN_WORDS: &[&str] = &[
    "wireguard",
    "openvpn",
    "tap-windows",
    "wintun",
    "nordlynx",
    "protonvpn",
    "anyconnect",
    "fortinet",
    "tailscale",
    "zerotier",
    "cloudflare warp",
];
/// V1 VpnLike: a VPN adapter by its name or driver description.
pub(super) fn vpn_like(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    VPN_WORDS.iter().any(|w| t.contains(w))
        || t.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "vpn")
}
/// The name to show: a TAP adapter keeps a generic "Ethernet 3" name, its description says more.
pub(super) fn vpn_name(ppp: bool, name: &str, description: &str) -> Option<String> {
    if !ppp && !vpn_like(&format!("{description} {name}")) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let generic = lower.starts_with("ethernet") || lower.starts_with("local area connection");
    Some(if ppp || !generic { name } else { description }.into())
}

fn reg_sz(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: a typed string read into a local buffer.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
        .ok()
        .ok()?;
    }
    let n = (len as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}
const NETWORK_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
/// Adapter GUID (upper case, braced) -> driver description.
fn descriptions() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut key = HKEY::default();
    // SAFETY: read-only enumeration of one fixed key, closed below.
    unsafe {
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(NETWORK_CLASS),
            None,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 64];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(
                key,
                i,
                Some(PWSTR(name.as_mut_ptr())),
                &mut n,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let sub = format!(
                r"{NETWORK_CLASS}\{}",
                String::from_utf16_lossy(&name[..n as usize])
            );
            if let (Some(id), Some(desc)) =
                (reg_sz(&sub, "NetCfgInstanceId"), reg_sz(&sub, "DriverDesc"))
            {
                out.insert(id.to_ascii_uppercase(), desc);
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}
fn find_vpn() -> Option<String> {
    let profiles = NetworkInformation::GetConnectionProfiles().ok()?;
    let mut descs: Option<HashMap<String, String>> = None;
    for p in profiles {
        if p.GetNetworkConnectivityLevel()
            .is_ok_and(|l| l == NetworkConnectivityLevel::None)
        {
            continue;
        }
        let Ok(adapter) = p.NetworkAdapter() else {
            continue;
        };
        // (23: ppp, Windows' own VPN connections)
        let ppp = adapter.IanaInterfaceType().is_ok_and(|t| t == 23);
        let id = adapter
            .NetworkAdapterId()
            .map(|g| format!("{{{g:?}}}").to_ascii_uppercase())
            .unwrap_or_default();
        let name = reg_sz(
            &format!(
                r"SYSTEM\CurrentControlSet\Control\Network\{{4D36E972-E325-11CE-BFC1-08002BE10318}}\{id}\Connection"
            ),
            "Name",
        )
        .or_else(|| p.ProfileName().ok().map(|s| s.to_string()))
        .unwrap_or_default();
        let desc = descs
            .get_or_insert_with(descriptions)
            .get(&id)
            .cloned()
            .unwrap_or_default();
        if let Some(v) = vpn_name(ppp, &name, &desc) {
            return Some(v);
        }
    }
    None
}
fn hotspot() -> Option<u32> {
    let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
    let m = NetworkOperatorTetheringManager::CreateFromConnectionProfile(&p).ok()?;
    (m.TetheringOperationalState().ok()? == TetheringOperationalState::On)
        .then(|| m.ClientCount().unwrap_or(0))
}

/// How long the internet must stay gone (or back) before it is told: blips stay silent.
const SETTLE: Duration = Duration::from_secs(5);

/// Internet lost / back (alive 10). Only a loss of a Wi-Fi connection is told at first, and
/// "back" only after a told loss.
// shortcut: with a VPN up the internet profile is its adapter, so a Wi-Fi drop behind it is not
// told; read the physical adapter if the owner runs a VPN all day.
#[derive(Default)]
pub(super) struct Link {
    online: Option<bool>,
    wifi: bool,
    told: bool,
    since: Option<Instant>,
}
impl Link {
    /// Some(false): lost; Some(true): back.
    fn step(&mut self, online: bool, wifi: bool, now: Instant) -> Option<bool> {
        // The first read, and any read that agrees with what is known.
        if self.online.is_none_or(|known| known == online) {
            self.online = Some(online);
            self.since = None;
            if online {
                self.wifi = wifi;
            }
            return None;
        }
        if now.saturating_duration_since(*self.since.get_or_insert(now)) < SETTLE {
            return None;
        }
        self.online = Some(online);
        self.since = None;
        if online {
            self.wifi = wifi;
            return std::mem::take(&mut self.told).then_some(true);
        }
        self.told = self.wifi;
        self.told.then_some(false)
    }
    fn due(&self) -> Option<Instant> {
        self.since.map(|at| at + SETTLE)
    }
}
/// (internet reachable, over Wi-Fi). No profile is offline.
fn internet_now() -> (bool, bool) {
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else {
        return (false, false);
    };
    let online = p
        .GetNetworkConnectivityLevel()
        .is_ok_and(|l| l == NetworkConnectivityLevel::InternetAccess);
    (online, p.IsWlanConnectionProfile().unwrap_or(false))
}

pub(super) struct Net {
    link: Link,
    token: Option<i64>,
    next: Option<Instant>,
}
impl Net {
    pub(super) fn new(signal: Arc<Signal>) -> Self {
        let token = NetworkInformation::NetworkStatusChanged(
            &NetworkStatusChangedEventHandler::new(move |_| {
                signal.mark(NET);
                Ok(())
            }),
        )
        .ok();
        Self {
            link: Link::default(),
            token,
            next: None,
        }
    }
    pub(super) fn due(&self) -> Option<Instant> {
        self.next.into_iter().chain(self.link.due()).min()
    }
    /// A settled change of the internet since the last call.
    pub(super) fn internet(&mut self, now: Instant) -> Option<bool> {
        let (online, wifi) = internet_now();
        self.link.step(online, wifi, now)
    }
    pub(super) fn read(&mut self, now: Instant) -> (Option<String>, Option<u32>) {
        let hot = hotspot();
        self.next = hot.map(|_| now + Duration::from_secs(30));
        (find_vpn(), hot)
    }
}
impl Drop for Net {
    fn drop(&mut self) {
        if let Some(t) = self.token {
            let _ = NetworkInformation::RemoveNetworkStatusChanged(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blips_stay_silent_and_only_a_lost_wifi_is_told() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut l = Link::default();
        assert_eq!(
            l.step(true, true, at(0)),
            None,
            "the first read is not news"
        );
        assert_eq!(l.step(false, false, at(1)), None);
        assert_eq!(l.due(), Some(at(6)));
        assert_eq!(l.step(true, true, at(3)), None, "a blip");
        assert_eq!(l.due(), None);
        assert_eq!(l.step(false, false, at(10)), None);
        assert_eq!(l.step(false, false, at(15)), Some(false));
        assert_eq!(l.step(false, false, at(30)), None, "told once");
        assert_eq!(l.step(true, true, at(31)), None);
        assert_eq!(l.step(true, true, at(36)), Some(true));
        // Cable: its loss and return are silent.
        let mut l = Link::default();
        l.step(true, false, at(0));
        l.step(false, false, at(1));
        assert_eq!(l.step(false, false, at(9)), None);
        l.step(true, false, at(10));
        assert_eq!(l.step(true, false, at(20)), None);
        // Starting offline says nothing, nor does the first connection.
        let mut l = Link::default();
        assert_eq!(l.step(false, false, at(0)), None);
        l.step(true, true, at(1));
        assert_eq!(l.step(true, true, at(9)), None);
    }
    #[test]
    fn vpn_adapters() {
        assert!(vpn_like("WireGuard Tunnel wg0") && vpn_like("Work VPN"));
        assert!(!vpn_like("Intel(R) Wi-Fi 6E AX211") && !vpn_like("vpnkit-free"));
        assert_eq!(vpn_name(false, "Wi-Fi", "Intel(R) Wi-Fi 6E"), None);
        assert_eq!(
            vpn_name(false, "Ethernet 3", "TAP-Windows Adapter V9").as_deref(),
            Some("TAP-Windows Adapter V9")
        );
        assert_eq!(
            vpn_name(false, "NordLynx", "NordLynx Tunnel").as_deref(),
            Some("NordLynx")
        );
        assert_eq!(
            vpn_name(true, "Office", "WAN Miniport").as_deref(),
            Some("Office")
        );
    }
}
