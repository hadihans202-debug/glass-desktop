//! Wi-Fi events from Windows' WLAN service: scans, the outcome of a connect, joining with a
//! password, the live link line and V1's network tools.
//! Never log or persist network names or keys.
use crate::{
    controls::{Permit, Secret, Tool},
    panel_data::{Item, Wlan},
};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    fmt::Write as _,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::Receiver,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp, WiFi::*},
        System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, Result, w},
};

/// One WLAN auto-config notification. `profile` and `reason` are set for connect outcomes only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Note {
    pub code: i32,
    pub reason: u32,
    pub profile: String,
}
pub(crate) const COMPLETE: i32 = wlan_notification_acm_connection_complete.0;
pub(crate) const FAILED: i32 = wlan_notification_acm_connection_attempt_fail.0;

type Listener = Box<dyn Fn(Note) -> bool + Send>;
// Keyed by a number, not a pointer: a callback racing a closed handle finds no key and does nothing.
static LISTENERS: Mutex<BTreeMap<usize, Listener>> = Mutex::new(BTreeMap::new());
static NEXT: AtomicUsize = AtomicUsize::new(1);

unsafe extern "system" fn notified(data: *mut L2_NOTIFICATION_DATA, key: *mut c_void) {
    // SAFETY: WLAN passes a valid notification for the length of this call.
    let Some(d) = (unsafe { data.as_ref() }) else {
        return;
    };
    if d.NotificationSource != WLAN_NOTIFICATION_SOURCE_ACM {
        return;
    }
    let code = d.NotificationCode as i32;
    let mut note = Note {
        code,
        ..Default::default()
    };
    let header = std::mem::offset_of!(WLAN_CONNECTION_NOTIFICATION_DATA, strProfileXml);
    if (code == COMPLETE || code == FAILED) && !d.pData.is_null() && d.dwDataSize as usize >= header
    {
        // SAFETY: for these two codes pData is a WLAN_CONNECTION_NOTIFICATION_DATA of dwDataSize bytes.
        let c = unsafe { &*d.pData.cast::<WLAN_CONNECTION_NOTIFICATION_DATA>() };
        note.reason = c.wlanReasonCode;
        let name = &c.strProfileName;
        note.profile =
            String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
    }
    if let Ok(mut map) = LISTENERS.lock() {
        let key = key as usize;
        if map.get(&key).is_some_and(|f| !f(note)) {
            map.remove(&key);
        }
    }
}

impl Wlan {
    /// Call `f` for every auto-config notification on this handle until it returns false or the handle closes.
    pub(crate) fn listen(&mut self, f: impl Fn(Note) -> bool + Send + 'static) -> Result<()> {
        let key = NEXT.fetch_add(1, Ordering::Relaxed);
        LISTENERS
            .lock()
            .map_err(|_| E_FAIL)?
            .insert(key, Box::new(f));
        self.key = key;
        // SAFETY: live handle; the context is a plain number that is never dereferenced.
        WIN32_ERROR(unsafe {
            WlanRegisterNotification(
                self.handle,
                WLAN_NOTIFICATION_SOURCE_ACM,
                true,
                Some(notified),
                Some(key as *const c_void),
                None,
                None,
            )
        })
        .ok()
    }
    /// Ask the adapter for a fresh scan. Windows answers with scan_complete or scan_fail (~1-4 s).
    pub(crate) fn scan(&self) -> Result<()> {
        // SAFETY: live handle and interface from WlanEnumInterfaces; no SSID or IE filter.
        WIN32_ERROR(unsafe { WlanScan(self.handle, &self.interface, None, None, None) }).ok()
    }
    pub(crate) fn forget(&self) {
        if let Ok(mut map) = LISTENERS.lock() {
            map.remove(&self.key);
        }
    }
}

/// Wait for Windows' answer to a connect to `profile`: Ok on success, E_FAIL when it failed, a
/// time-out error when nothing came in time.
pub(crate) fn outcome(notes: &Receiver<Note>, profile: &str, limit: Duration) -> Result<()> {
    let end = Instant::now() + limit;
    loop {
        let note = notes
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .map_err(|_| ERROR_TIMEOUT.to_hresult())?;
        if note.profile != profile {
            continue;
        }
        if note.code == COMPLETE && note.reason == 0 {
            return Ok(());
        }
        if note.code == COMPLETE || note.code == FAILED {
            return Err(match note.reason {
                WLAN_REASON_CODE_MSMSEC_PSK_MISMATCH_SUSPECTED => {
                    ERROR_INVALID_PASSWORD.to_hresult()
                }
                WLAN_REASON_CODE_NETWORK_NOT_AVAILABLE => ERROR_NOT_FOUND.to_hresult(),
                _ => E_FAIL,
            }
            .into());
        }
    }
}

impl Wlan {
    /// Every entry of Windows' cached network list (no scan).
    pub(crate) fn available(&self, mut f: impl FnMut(&WLAN_AVAILABLE_NETWORK)) -> Result<()> {
        // SAFETY: read only Windows' cached, counted list. It owns every entry and is freed
        // after `f` has seen them.
        unsafe {
            let mut list = std::ptr::null_mut();
            WIN32_ERROR(WlanGetAvailableNetworkList(
                self.handle,
                &self.interface,
                0,
                None,
                &mut list,
            ))
            .ok()?;
            if list.is_null() {
                return Err(E_FAIL.into());
            }
            let count = (*list).dwNumberOfItems.min(256) as usize;
            std::slice::from_raw_parts(
                (&raw const (*list).Network).cast::<WLAN_AVAILABLE_NETWORK>(),
                count,
            )
            .iter()
            .for_each(&mut f);
            WlanFreeMemory(list.cast());
        }
        Ok(())
    }
    /// One interface value from WlanQueryInterface, copied out.
    fn query<T: Copy>(&self, code: WLAN_INTF_OPCODE) -> Option<T> {
        // SAFETY: WLAN allocates `size` bytes for this opcode; read only when it covers a T,
        // then free it.
        unsafe {
            let (mut size, mut data) = (0u32, std::ptr::null_mut());
            WIN32_ERROR(WlanQueryInterface(
                self.handle,
                &self.interface,
                code,
                None,
                &mut size,
                &mut data,
                None,
            ))
            .ok()
            .ok()?;
            let value = (size as usize >= std::mem::size_of::<T>() && !data.is_null())
                .then(|| data.cast::<T>().read_unaligned());
            if !data.is_null() {
                WlanFreeMemory(data);
            }
            value
        }
    }
    /// The network in use: "5 GHz · 867 Mbps" (V1's card line without the live speed).
    fn link(&self) -> Option<String> {
        let c: WLAN_CONNECTION_ATTRIBUTES = self.query(wlan_intf_opcode_current_connection)?;
        if c.isState != wlan_interface_state_connected {
            return None;
        }
        let assoc = c.wlanAssociationAttributes;
        Some(link_text(self.frequency(assoc.dot11Bssid), assoc.ulRxRate))
    }

    fn frequency(&self, bssid: [u8; 6]) -> Option<u32> {
        // SAFETY: inspect only complete entries inside the system-reported allocation.
        // The BSSID remains local, and the returned list is freed once.
        unsafe {
            let mut list = std::ptr::null_mut();
            WIN32_ERROR(WlanGetNetworkBssList(
                self.handle,
                &self.interface,
                None,
                dot11_BSS_type_any,
                false,
                None,
                &mut list,
            ))
            .ok()
            .ok()?;
            if list.is_null() {
                return None;
            }
            let bytes = ((*list).dwTotalSize as usize)
                .saturating_sub(std::mem::offset_of!(WLAN_BSS_LIST, wlanBssEntries));
            let count = ((*list).dwNumberOfItems as usize)
                .min(bytes / std::mem::size_of::<WLAN_BSS_ENTRY>());
            let entries = std::slice::from_raw_parts(
                (&raw const (*list).wlanBssEntries).cast::<WLAN_BSS_ENTRY>(),
                count,
            );
            let freq = entries
                .iter()
                .find(|e| e.dot11Bssid == bssid)
                .map(|e| e.ulChCenterFrequency);
            WlanFreeMemory(list.cast());
            freq
        }
    }
}

/// Channel numbers overlap across bands. Windows reports center frequency in kHz.
fn link_text(khz: Option<u32>, rate_kbps: u32) -> String {
    let band = match khz {
        Some(2_400_000..=2_500_000) => "2.4 GHz",
        Some(4_900_000..=5_895_000) => "5 GHz",
        Some(5_925_000..=7_125_000) => "6 GHz",
        _ => "",
    };
    let rate = (rate_kbps >= 1000).then(|| format!("{} Mbps", rate_kbps / 1000));
    [Some(band.to_string()), rate]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// V1 NetTools.Rate: "1.2 MB/s", "120 MB/s", "40 KB/s".
fn rate(bytes_per_s: f64) -> String {
    if bytes_per_s >= 1e8 {
        format!("{:.0} MB/s", bytes_per_s / 1e6)
    } else if bytes_per_s >= 1e6 {
        format!("{:.1} MB/s", bytes_per_s / 1e6)
    } else {
        format!("{:.0} KB/s", bytes_per_s / 1e3)
    }
}

/// The connected row's live line, sampled each second while the Wi-Fi page is open (V1 Live).
#[derive(Default)]
pub(crate) struct Live {
    pub(crate) link: Option<String>,
    last: Option<(u64, u64, Instant)>,
    rates: String,
}
impl Live {
    /// Read the link (once per change) and the byte counters, and put the line on the connected
    /// row. True when the row's line changed.
    pub(crate) fn sample(&mut self, wlan: &Wlan, list: &mut [Item]) -> bool {
        let Some(row) = list.iter_mut().find(|n| n.connected) else {
            self.last = None;
            return false;
        };
        if self.link.is_none() {
            self.link = Some(wlan.link().unwrap_or_default());
        }
        let now = Instant::now();
        if let Some(a) = adapter() {
            if let Some((rx, tx, at)) = self.last {
                let s = now.duration_since(at).as_secs_f64().max(0.1);
                self.rates = format!(
                    "↓ {}  ↑ {}",
                    rate(a.InOctets.saturating_sub(rx) as f64 / s),
                    rate(a.OutOctets.saturating_sub(tx) as f64 / s)
                );
            }
            self.last = Some((a.InOctets, a.OutOctets, now));
        }
        let rates = if self.rates.is_empty() {
            "↓ …  ↑ …"
        } else {
            &self.rates
        };
        let detail = match self.link.as_deref() {
            Some(l) if !l.is_empty() => format!("{l} · {rates}"),
            _ => rates.to_string(),
        };
        let changed = row.detail != detail;
        row.detail = detail;
        changed
    }
}

/// The Wi-Fi adapter that is up (the first, as Wlan::open uses the first interface).
fn adapter() -> Option<MIB_IF_ROW2> {
    // SAFETY: GetIfTable2 returns a counted table that is copied from and freed here.
    unsafe {
        let mut table = std::ptr::null_mut();
        GetIfTable2(&mut table).ok().ok()?;
        if table.is_null() {
            return None;
        }
        let rows = std::slice::from_raw_parts(
            (&raw const (*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        let row = rows
            .iter()
            .find(|r| {
                r.Type == IF_TYPE_IEEE80211
                    && r.OperStatus == IfOperStatusUp
                    && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0
            })
            .copied();
        FreeMibTable(table.cast());
        row
    }
}

/// What a network asks for, by name (V1 SecurityName).
pub(crate) fn security(auth: DOT11_AUTH_ALGORITHM, secured: bool) -> &'static str {
    match auth {
        DOT11_AUTH_ALGO_80211_OPEN if !secured => "Open",
        DOT11_AUTH_ALGO_80211_OPEN | DOT11_AUTH_ALGO_80211_SHARED_KEY => "WEP",
        DOT11_AUTH_ALGO_OWE => "Enhanced Open",
        DOT11_AUTH_ALGO_WPA | DOT11_AUTH_ALGO_WPA_PSK | DOT11_AUTH_ALGO_WPA_NONE => "WPA",
        DOT11_AUTH_ALGO_RSNA => "WPA2-Enterprise",
        DOT11_AUTH_ALGO_RSNA_PSK => "WPA2-Personal",
        DOT11_AUTH_ALGO_WPA3_SAE => "WPA3-Personal",
        DOT11_AUTH_ALGO_WPA3 | DOT11_AUTH_ALGO_WPA3_ENT => "WPA3-Enterprise",
        _ => "Secured",
    }
}

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
}

/// Windows' WLAN profile XML for a new network, the key XML-escaped. Enterprise (802.1X) networks
/// need a sign-in this can't do (E_NOTIMPL); a key that can't fit is E_INVALIDARG.
pub(crate) fn profile(
    ssid: &[u8],
    auth: DOT11_AUTH_ALGORITHM,
    cipher: DOT11_CIPHER_ALGORITHM,
    key: &str,
) -> Result<Secret> {
    let authentication = match auth {
        DOT11_AUTH_ALGO_80211_OPEN => "open",
        DOT11_AUTH_ALGO_80211_SHARED_KEY => "shared",
        DOT11_AUTH_ALGO_WPA_PSK => "WPAPSK",
        DOT11_AUTH_ALGO_RSNA_PSK => "WPA2PSK",
        DOT11_AUTH_ALGO_WPA3_SAE => "WPA3SAE",
        DOT11_AUTH_ALGO_OWE => "OWE",
        _ => return Err(E_NOTIMPL.into()),
    };
    let encryption = match cipher {
        DOT11_CIPHER_ALGO_NONE => "none",
        DOT11_CIPHER_ALGO_WEP40 | DOT11_CIPHER_ALGO_WEP104 | DOT11_CIPHER_ALGO_WEP => "WEP",
        DOT11_CIPHER_ALGO_TKIP => "TKIP",
        DOT11_CIPHER_ALGO_GCMP => "GCMP",
        DOT11_CIPHER_ALGO_GCMP_256 => "GCMP256",
        _ => "AES",
    };
    if !crate::controls::key_fits(security(auth, encryption != "none"), key) {
        return Err(E_INVALIDARG.into());
    }
    let name = String::from_utf8_lossy(ssid);
    let mut x = Secret(String::with_capacity(2048));
    let o = &mut x.0;
    o.push_str(r#"<?xml version="1.0"?><WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1"><name>"#);
    escape(o, &name);
    o.push_str("</name><SSIDConfig><SSID><hex>");
    for b in ssid {
        let _ = write!(o, "{b:02X}");
    }
    o.push_str("</hex><name>");
    escape(o, &name);
    let _ = write!(
        o,
        "</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{authentication}</authentication><encryption>{encryption}</encryption><useOneX>false</useOneX></authEncryption>"
    );
    if !key.is_empty() {
        let kind = if encryption == "WEP" || (key.len() == 64 && authentication != "WPA3SAE") {
            "networkKey"
        } else {
            "passPhrase"
        };
        let _ = write!(
            o,
            "<sharedKey><keyType>{kind}</keyType><protected>false</protected><keyMaterial>"
        );
        escape(o, key);
        o.push_str("</keyMaterial></sharedKey>");
    }
    o.push_str("</security></MSM></WLANProfile>");
    Ok(x)
}

/// Call `f` with `text` as a nul-terminated wide string, zeroed afterwards.
fn wide<R>(text: &str, f: impl FnOnce(PCWSTR) -> R) -> R {
    let mut w: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let r = f(PCWSTR(w.as_ptr()));
    w.fill(0);
    std::hint::black_box(&w);
    r
}

/// Connect with a saved profile and wait for Windows' answer (15 s at most).
pub(crate) fn connect(wlan: &mut Wlan, name: &str) -> Result<()> {
    let (tx, notes) = std::sync::mpsc::sync_channel(32);
    wlan.listen(move |n| {
        !matches!(
            tx.try_send(n),
            Err(std::sync::mpsc::TrySendError::Disconnected(_))
        )
    })?;
    let profile = HSTRING::from(name);
    let options = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(profile.as_ptr()),
        dot11BssType: dot11_BSS_type_any,
        ..Default::default()
    };
    // SAFETY: live handle and interface; the parameters and the name live through the call.
    WIN32_ERROR(unsafe { WlanConnect(wlan.handle, &wlan.interface, &options, None) }).ok()?;
    // WlanConnect only starts it: the answer comes as a notification.
    outcome(&notes, name, Duration::from_secs(15))
}

/// Join `ssid` with `key`: a profile with the key goes to Windows, then a connect. A failed join
/// puts back the network's old profile, or removes the new one: a wrong key is never kept.
pub(crate) fn join(ssid: &str, key: &Secret, permit: &Permit) -> Result<()> {
    let mut wlan = Wlan::open()?;
    let mut found = None;
    wlan.available(|row| {
        let len = (row.dot11Ssid.uSSIDLength as usize).min(32);
        let raw = &row.dot11Ssid.ucSSID[..len];
        if found.is_none() && len > 0 && String::from_utf8_lossy(raw) == ssid {
            found = Some((
                raw.to_vec(),
                row.dot11DefaultAuthAlgorithm,
                row.dot11DefaultCipherAlgorithm,
            ));
        }
    })?;
    let (raw, auth, cipher) = found.ok_or(ERROR_NOT_FOUND.to_hresult())?;
    let xml = profile(&raw, auth, cipher, &key.0)?;
    let name = HSTRING::from(ssid);
    // SAFETY: live handle; WLAN allocates the XML, which is copied, zeroed and freed here.
    let before = unsafe {
        let mut text = windows::core::PWSTR::null();
        (WIN32_ERROR(WlanGetProfile(
            wlan.handle,
            &wlan.interface,
            &name,
            None,
            &mut text,
            None,
            None,
        )) == ERROR_SUCCESS
            && !text.is_null())
        .then(|| {
            let units = text.as_wide();
            let old = Secret(String::from_utf16_lossy(units));
            std::ptr::write_bytes(text.0, 0, units.len());
            WlanFreeMemory(text.0.cast());
            old
        })
    };
    let (handle, interface) = (wlan.handle, wlan.interface);
    let set = |xml: &Secret| {
        let mut reason = 0;
        wide(&xml.0, |text| {
            // SAFETY: live handle; the profile text lives through the call.
            WIN32_ERROR(unsafe {
                WlanSetProfile(
                    handle,
                    &interface,
                    0,
                    text,
                    PCWSTR::null(),
                    true,
                    None,
                    &mut reason,
                )
            })
        })
    };
    permit.check()?;
    // Windows refused the profile (a key it can't take): nothing was saved.
    set(&xml).ok().map_err(|_| E_INVALIDARG)?;
    let result = connect(&mut wlan, ssid);
    if result.is_err() {
        match &before {
            Some(old) => {
                let _ = set(old);
            }
            // SAFETY: live handle; the name lives through the call.
            None => unsafe {
                WlanDeleteProfile(handle, &interface, &name, None);
            },
        }
    }
    result
}

/// Privileged network jobs use the same fixed ModePicker entry as Settings.
pub(crate) fn tool(tool: Tool, permit: &Permit) -> Result<()> {
    if cfg!(test) {
        return Err(E_ACCESSDENIED.into());
    }
    permit.check()?;
    match tool {
        Tool::FlushDns => maintenance("admin_dns"),
        Tool::RenewIp => {
            renew_alias().ok_or(E_NOTIMPL)?;
            maintenance("admin_renew")
        }
        Tool::ResetWinsock => maintenance("admin_winsock"),
        Tool::CopyIp => copy(&ipv4().ok_or(E_NOTIMPL)?),
        Tool::SpeedTest => open(w!("https://fast.com")),
        Tool::Settings => open(w!("ms-settings:network-wifi")),
    }
}

/// The Wi-Fi adapter's IPv4 address.
fn ipv4() -> Option<String> {
    use windows::Networking::{Connectivity::NetworkInformation, HostNameType};
    let id = adapter()?.InterfaceGuid;
    NetworkInformation::GetHostNames()
        .ok()?
        .into_iter()
        .find(|h| {
            h.Type().ok() == Some(HostNameType::Ipv4)
                && h.IPInformation()
                    .and_then(|i| i.NetworkAdapter())
                    .and_then(|n| n.NetworkAdapterId())
                    .is_ok_and(|g| g == id)
        })
        .and_then(|h| h.CanonicalName().ok())
        .map(|n| n.to_string())
}

fn open(target: PCWSTR) -> Result<()> {
    // SAFETY: a verb and a static target string.
    let r = unsafe { ShellExecuteW(None, w!("open"), target, None, None, SW_SHOWNORMAL) };
    if r.0 as isize > 32 {
        Ok(())
    } else {
        Err(E_FAIL.into())
    }
}

// Resolve only the live physical WLAN adapter, inside the helper as well as on the caller.
// ipconfig accepts wildcard adapters even without a command shell.
pub fn renew_alias() -> Option<String> {
    let a = adapter()?;
    let name = String::from_utf16(a.Alias.split(|c| *c == 0).next()?).ok()?;
    valid_alias(&name).then_some(name)
}
fn valid_alias(name: &str) -> bool {
    !name.trim().is_empty()
        && !name.contains(['*', '?', '"', '/', '\\'])
        && !name.chars().any(char::is_control)
}
#[test]
fn wifi_renew_is_one_adapter_only() {
    assert!(valid_alias("Wi-Fi 2"));
    for s in ["", " ", "*", "Wi?Fi", "/all", "Wi\nFi"] {
        assert!(!valid_alias(s));
    }
}

fn maintenance(job: &str) -> Result<()> {
    if crate::app_actions::maintenance(job) == Some(0) {
        Ok(())
    } else {
        Err(E_FAIL.into())
    }
}

pub(crate) fn copy(text: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: the clipboard is opened and closed here; the block goes to the clipboard on
    // success and is freed here otherwise.
    unsafe {
        OpenClipboard(None)?;
        let result = (|| {
            EmptyClipboard()?;
            let block = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)?;
            let p = GlobalLock(block).cast::<u16>();
            if p.is_null() {
                let _ = GlobalFree(Some(block));
                return Err(E_FAIL.into());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), p, units.len());
            let _ = GlobalUnlock(block);
            if let Err(e) = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(block.0))) {
                let _ = GlobalFree(Some(block));
                return Err(e);
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// The scan that was asked for is over, with or without news.
pub(crate) fn scanned(code: i32) -> bool {
    code == wlan_notification_acm_scan_complete.0 || code == wlan_notification_acm_scan_fail.0
}
/// Notifications after which the network list may have changed.
pub(crate) fn lists(code: i32) -> bool {
    [
        wlan_notification_acm_scan_complete,
        wlan_notification_acm_scan_list_refresh,
        wlan_notification_acm_network_available,
        wlan_notification_acm_network_not_available,
        wlan_notification_acm_connection_complete,
        wlan_notification_acm_connection_attempt_fail,
        wlan_notification_acm_disconnected,
        wlan_notification_acm_interface_arrival,
        wlan_notification_acm_interface_removal,
    ]
    .iter()
    .any(|c| c.0 == code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    fn note(code: i32, reason: u32, profile: &str) -> Note {
        Note {
            code,
            reason,
            profile: profile.into(),
        }
    }
    #[test]
    fn connect_outcome_from_notes() {
        let (tx, rx) = mpsc::channel();
        let scan = wlan_notification_acm_scan_complete.0;
        for n in [
            note(scan, 0, ""),
            note(FAILED, 1, "other"),
            note(COMPLETE, 0, "fixture"),
        ] {
            tx.send(n).expect("send");
        }
        assert!(outcome(&rx, "fixture", Duration::from_secs(1)).is_ok());
        tx.send(note(FAILED, 0x48000, "fixture")).expect("send");
        assert_eq!(
            outcome(&rx, "fixture", Duration::from_secs(1)).map_err(|e| e.code()),
            Err(E_FAIL)
        );
        tx.send(note(COMPLETE, 5, "fixture")).expect("send");
        assert!(outcome(&rx, "fixture", Duration::from_secs(1)).is_err());
        tx.send(note(COMPLETE, 0, "other")).expect("send");
        let t = Instant::now();
        assert_eq!(
            outcome(&rx, "fixture", Duration::from_millis(60)).map_err(|e| e.code()),
            Err(ERROR_TIMEOUT.to_hresult())
        );
        assert!(t.elapsed() < Duration::from_secs(1));
        assert!(lists(scan) && !lists(wlan_notification_acm_connection_start.0));
        assert!(scanned(scan) && scanned(wlan_notification_acm_scan_fail.0));
        assert!(!scanned(COMPLETE));
        // Why it failed: a wrong key and an out-of-range network are told apart.
        for (reason, code) in [
            (
                WLAN_REASON_CODE_MSMSEC_PSK_MISMATCH_SUSPECTED,
                ERROR_INVALID_PASSWORD.to_hresult(),
            ),
            (
                WLAN_REASON_CODE_NETWORK_NOT_AVAILABLE,
                ERROR_NOT_FOUND.to_hresult(),
            ),
        ] {
            tx.send(note(FAILED, reason, "fixture")).expect("send");
            assert_eq!(
                outcome(&rx, "fixture", Duration::from_secs(1)).map_err(|e| e.code()),
                Err(code)
            );
        }
    }
    #[test]
    fn profile_xml_escapes_the_key_and_fits_the_security() {
        let xml = profile(
            "Café & <Home>".as_bytes(),
            DOT11_AUTH_ALGO_RSNA_PSK,
            DOT11_CIPHER_ALGO_CCMP,
            r#"pa<ss&"wo'rd>"#,
        )
        .expect("wpa2");
        let x = &xml.0;
        assert!(x.contains("<name>Café &amp; &lt;Home&gt;</name>"));
        assert!(x.contains("<hex>436166C3A92026203C486F6D653E</hex>"));
        assert!(x.contains("<authentication>WPA2PSK</authentication><encryption>AES</encryption>"));
        assert!(x.contains("<keyType>passPhrase</keyType>"));
        assert!(x.contains("<keyMaterial>pa&lt;ss&amp;&quot;wo&apos;rd&gt;</keyMaterial>"));
        assert!(!x.contains("pa<ss"));
        // Open: no key at all; a key for an open network is refused.
        let open = profile(
            b"Lobby",
            DOT11_AUTH_ALGO_80211_OPEN,
            DOT11_CIPHER_ALGO_NONE,
            "",
        )
        .expect("open");
        assert!(open.0.contains("<encryption>none</encryption>") && !open.0.contains("sharedKey"));
        let code = |r: Result<Secret>| r.map(|_| ()).map_err(|e| e.code());
        assert_eq!(
            code(profile(
                b"Lobby",
                DOT11_AUTH_ALGO_80211_OPEN,
                DOT11_CIPHER_ALGO_NONE,
                "x"
            )),
            Err(E_INVALIDARG)
        );
        // WEP and a 64-digit hex WPA key are network keys; WPA3 and TKIP keep their names.
        let wep = profile(
            b"Old",
            DOT11_AUTH_ALGO_80211_OPEN,
            DOT11_CIPHER_ALGO_WEP,
            "abcde",
        )
        .expect("wep");
        assert!(wep.0.contains("<encryption>WEP</encryption>"));
        assert!(wep.0.contains("<keyType>networkKey</keyType>"));
        let hex = "0123456789abcdef".repeat(4);
        let psk = profile(
            b"Hex",
            DOT11_AUTH_ALGO_WPA_PSK,
            DOT11_CIPHER_ALGO_TKIP,
            &hex,
        )
        .expect("hex");
        assert!(
            psk.0
                .contains("<authentication>WPAPSK</authentication><encryption>TKIP</encryption>")
        );
        assert!(psk.0.contains("<keyType>networkKey</keyType>"));
        let sae = profile(
            b"New",
            DOT11_AUTH_ALGO_WPA3_SAE,
            DOT11_CIPHER_ALGO_CCMP,
            "longenough",
        )
        .expect("sae");
        assert!(sae.0.contains("<authentication>WPA3SAE</authentication>"));
        // Too short, and enterprise (802.1X) networks this can't sign in to.
        assert_eq!(
            code(profile(
                b"Home",
                DOT11_AUTH_ALGO_RSNA_PSK,
                DOT11_CIPHER_ALGO_CCMP,
                "short"
            )),
            Err(E_INVALIDARG)
        );
        assert_eq!(
            code(profile(
                b"Work",
                DOT11_AUTH_ALGO_RSNA,
                DOT11_CIPHER_ALGO_CCMP,
                "longenough"
            )),
            Err(E_NOTIMPL)
        );
    }
    #[test]
    fn keys_names_and_the_live_line() {
        use crate::controls::key_fits;
        assert!(key_fits("WPA2-Personal", "12345678") && !key_fits("WPA2-Personal", "1234567"));
        assert!(!key_fits("WPA2-Personal", &"z".repeat(64)) && key_fits("WPA", &"A".repeat(64)));
        assert!(!key_fits("WPA3-Personal", "caf\u{e9}1234") && !key_fits("WPA", "tab\there1"));
        assert!(key_fits("WEP", "abcde") && key_fits("WEP", "0123456789"));
        assert!(!key_fits("WEP", "abcdef"));
        assert!(key_fits("Open", "") && !key_fits("Enhanced Open", "x"));
        for (auth, secured, name) in [
            (DOT11_AUTH_ALGO_RSNA_PSK, true, "WPA2-Personal"),
            (DOT11_AUTH_ALGO_WPA3_SAE, true, "WPA3-Personal"),
            (DOT11_AUTH_ALGO_80211_OPEN, false, "Open"),
            (DOT11_AUTH_ALGO_80211_OPEN, true, "WEP"),
            (DOT11_AUTH_ALGO_OWE, false, "Enhanced Open"),
            (DOT11_AUTH_ALGO_RSNA, true, "WPA2-Enterprise"),
            (DOT11_AUTH_ALGORITHM(99), true, "Secured"),
        ] {
            assert_eq!(security(auth, secured), name);
        }
        assert_eq!(link_text(Some(5_805_000), 866_700), "5 GHz · 866 Mbps");
        assert_eq!(link_text(Some(2_437_000), 144_000), "2.4 GHz · 144 Mbps");
        assert_eq!(link_text(None, 0), "");
        assert_eq!(link_text(Some(5_975_000), 866_700), "6 GHz · 866 Mbps");
        assert_eq!(link_text(Some(0), 144_000), "144 Mbps");
        assert_eq!(rate(40_400.), "40 KB/s");
        assert_eq!(rate(1_250_000.), "1.2 MB/s");
        assert_eq!(rate(123_000_000.), "123 MB/s");
        let mut key = Secret::new();
        for c in "ab".chars() {
            key.push(c)
        }
        key.pop();
        assert_eq!((key.len(), key.reveal()), (1, "a"));
        for _ in 0..200 {
            key.push('x')
        }
        assert_eq!(key.len(), 128);
    }
    /// Read-only, on this PC: the list, the link line, the adapter and its address. Prints counts
    /// and shapes only, never a network name or address.
    #[test]
    #[ignore = "reads this PC's Wi-Fi; run by hand"]
    fn real_reads_without_names() {
        let w = Wlan::open().expect("wlan");
        let mut list = w.networks().expect("list");
        let named = list.iter().filter(|n| !n.security.is_empty()).count();
        let mut live = Live::default();
        live.sample(&w, &mut list);
        std::thread::sleep(Duration::from_millis(1100));
        live.sample(&w, &mut list);
        let line = list.iter().find(|n| n.connected).map(|n| n.detail.clone());
        let shape = line.as_deref().map(|l| {
            l.chars()
                .map(|c| if c.is_ascii_digit() { '9' } else { c })
                .collect::<String>()
        });
        println!(
            "networks {} with security {named}; adapter {}; ipv4 {}; line {shape:?}",
            list.len(),
            adapter().is_some(),
            ipv4().is_some()
        );
        assert_eq!(named, list.len());
    }
}
