//! Connected Bluetooth headphones / speakers and their battery (V1 Earbuds + Bluetooth.Watch).
//! Windows' events (Bluetooth, audio devices, the screen coming back) only ring: 3 s later (a
//! connect comes in bursts and Windows reads the battery a moment later) Windows is asked afresh
//! what is connected and has sound, then every 60 s while one stays connected (V1's rates). So
//! an event lost in standby cannot leave a device behind.
use super::{BLUETOOTH, Earbuds, Signal};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothDevice, BluetoothLEDevice},
        Enumeration::{
            DeviceInformation, DeviceInformationCollection, DeviceInformationKind,
            DeviceInformationUpdate, DeviceWatcher, DeviceWatcherStatus,
        },
    },
    Foundation::{IPropertyValue, TypedEventHandler},
    core::{GUID, HSTRING, IInspectable, Interface, Result},
};
use windows_collections::{IIterable, IMapView};
use windows_future::IAsyncOperation;

const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";
const CLASS: &str = "System.Devices.ClassGuid";
// DEVPKEY_Device_IsPresent.
const PRESENT: &str = "{540B947E-8B40-45BC-A8A2-6A0B894CBDA2} 5";
// The AudioEndpoint device class. A MEDIA node stays present without a connection.
const ENDPOINT: GUID = GUID::from_u128(0xc166523c_fe0c_4a94_a586_f1a80cfbbf3e);

/// The wait after an event or a resume, and between two tries when Windows gave no answer.
const SETTLE: Duration = Duration::from_secs(3);
/// The battery and the connection are read again this often while a device is shown.
const EVERY: Duration = Duration::from_secs(60);
/// Every island source shares this worker: a stuck Bluetooth stack holds one read no longer.
const ASK: Duration = Duration::from_secs(3);

// Debug only for the tests' asserts: a name or an id must never reach a log.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub(super) struct Bud {
    container: GUID,
    name: String,
    level: Option<u8>,
}
#[derive(Clone, Copy)]
enum Sound {
    /// Its battery level, if Windows has one.
    Yes(Option<u8>),
    No,
    /// Windows gave no answer in time.
    Unknown,
}

/// V1: the first device with a known battery, else the first one.
fn choose(devices: &[Bud]) -> Option<Earbuds> {
    devices
        .iter()
        .find(|d| d.level.is_some())
        .or(devices.first())
        .map(|d| Earbuds {
            name: d.name.clone(),
            level: d.level,
        })
}
/// Which devices to ask for sound: the connected ones, one per container (a device can have a
/// classic and an LE endpoint), and the known ones when a list is missing.
fn candidates(known: &[Bud], found: Vec<(GUID, String)>, complete: bool) -> Vec<(GUID, String)> {
    let kept = known
        .iter()
        .filter(|_| !complete)
        .map(|b| (b.container, b.name.clone()));
    let mut all: Vec<(GUID, String)> = vec![];
    for d in found.into_iter().chain(kept) {
        if all.iter().all(|a| a.0 != d.0) {
            all.push(d)
        }
    }
    all
}
/// What is shown now, how many of them are new, and whether an answer is missing.
fn merge(known: &[Bud], answers: Vec<(GUID, String, Sound)>) -> (Vec<Bud>, u32, bool) {
    let (mut shown, mut fresh, mut unsure) = (vec![], 0, false);
    for (container, name, sound) in answers {
        let old = known.iter().find(|b| b.container == container);
        match sound {
            Sound::Yes(level) => {
                fresh += u32::from(old.is_none());
                shown.push(Bud {
                    container,
                    name,
                    level,
                })
            }
            Sound::No => {}
            Sound::Unknown => {
                unsure = true;
                shown.extend(old.cloned())
            }
        }
    }
    (shown, fresh, unsure)
}
/// When to ask again without an event. Nothing shown and a sure answer: never.
fn again(shown: bool, unsure: bool, tries: u8) -> Option<Duration> {
    if unsure && tries < 2 {
        Some(SETTLE)
    } else {
        shown.then_some(EVERY)
    }
}
/// The check is long overdue: the PC slept through it.
fn late(check: Option<Instant>, now: Instant) -> bool {
    check.is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_secs(10))
}
/// New watchers after a resume or when one stopped (radio off, a stack restart), never in a loop.
fn renew(woke: bool, dead: bool, age: Duration) -> bool {
    (woke || dead) && age >= EVERY
}
/// The two read times after this pass, and whether a read is due now. An event or a resume
/// (re)arms the 3 s wait; only what is due is cleared, so a later settle keeps its own read.
fn arm(
    mut settle: Option<Instant>,
    mut check: Option<Instant>,
    bell: bool,
    woke: bool,
    now: Instant,
) -> (Option<Instant>, Option<Instant>, bool) {
    if bell || woke {
        settle = Some(now + SETTLE);
    }
    if woke {
        // A Bluetooth stack still waking up would call a connected device gone, then new.
        check = check.and(settle);
    }
    let due = |t: &mut Option<Instant>| t.take_if(|t| *t <= now).is_some();
    let read = due(&mut settle) | due(&mut check);
    (settle, check, read)
}
/// V1: what is connected when Glass starts is not new. Nothing counts before the first sure
/// read; returns whether one has happened now, and the count to report.
fn count(primed: bool, sure: bool, fresh: u32) -> (bool, u32) {
    (primed || sure, if primed { fresh } else { 0 })
}
/// Sound needs an AudioEndpoint node that is there (a MEDIA node stays without a connection).
/// A missing answer counts as present: it must not hide every headset.
fn has_sound(class: Option<GUID>, present: Option<bool>) -> bool {
    class == Some(ENDPOINT) && present.unwrap_or(true)
}

fn value(props: &IMapView<HSTRING, IInspectable>, key: &str) -> Option<IPropertyValue> {
    props.Lookup(&HSTRING::from(key)).ok()?.cast().ok()
}
fn keys(names: &[&str]) -> IIterable<HSTRING> {
    let names: Vec<HSTRING> = names.iter().map(|n| HSTRING::from(*n)).collect();
    names.into()
}
/// Paired devices, classic first.
fn selectors() -> [Result<HSTRING>; 2] {
    [
        BluetoothDevice::GetDeviceSelectorFromPairingState(true),
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
    ]
}

struct Watchers(Vec<DeviceWatcher>);
impl Watchers {
    fn start(signal: &Arc<Signal>) -> Self {
        let mut watchers = vec![];
        for aqs in selectors().into_iter().flatten() {
            let Ok(w) = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
                &aqs,
                &keys(&[CONNECTED, CONTAINER]),
                DeviceInformationKind::AssociationEndpoint,
            ) else {
                continue;
            };
            let s = signal.clone();
            let _ = w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
                move |_, _| {
                    s.mark(BLUETOOTH);
                    Ok(())
                },
            ));
            let s = signal.clone();
            let _ = w.Updated(
                &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
                    // Signal strength and the like change all the time.
                    if let Some(u) = u.as_ref()
                        && let Ok(props) = u.Properties()
                        && value(&props, CONNECTED).is_some()
                    {
                        s.mark(BLUETOOTH)
                    }
                    Ok(())
                }),
            );
            let s = signal.clone();
            let _ = w.Removed(
                &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, _| {
                    s.mark(BLUETOOTH);
                    Ok(())
                }),
            );
            let s = signal.clone();
            let _ = w.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
                s.mark(BLUETOOTH);
                Ok(())
            }));
            let s = signal.clone();
            let _ = w.Stopped(&TypedEventHandler::new(move |_, _| {
                s.mark(BLUETOOTH);
                Ok(())
            }));
            if w.Start().is_ok() {
                watchers.push(w)
            }
        }
        Self(watchers)
    }
    fn dead(&self) -> bool {
        // One that never started is missing from the list.
        self.0.len() < 2
            || self.0.iter().any(|w| {
                w.Status().is_ok_and(|s| {
                    s == DeviceWatcherStatus::Stopped || s == DeviceWatcherStatus::Aborted
                })
            })
    }
}
impl Drop for Watchers {
    fn drop(&mut self) {
        for w in &self.0 {
            let _ = w.Stop();
        }
    }
}

pub(super) struct Buds {
    signal: Arc<Signal>,
    watchers: Watchers,
    started: Instant,
    /// The screen came back since the last read.
    awake: Arc<AtomicBool>,
    _screen: crate::screen::Watch,
    /// The read an event asked for.
    settle: Option<Instant>,
    /// The next read without one.
    check: Option<Instant>,
    tries: u8,
    /// A sure read has happened: from now on a device not known is new.
    primed: bool,
    known: Vec<Bud>,
}
impl Buds {
    pub(super) fn new(signal: Arc<Signal>) -> Self {
        let awake = Arc::new(AtomicBool::new(false));
        let (a, s) = (awake.clone(), signal.clone());
        Self {
            watchers: Watchers::start(&signal),
            started: Instant::now(),
            awake,
            _screen: crate::screen::subscribe(move || {
                if !crate::screen::off() {
                    a.store(true, Ordering::Release);
                    s.mark(BLUETOOTH)
                }
            }),
            settle: None,
            check: None,
            tries: 0,
            primed: false,
            known: vec![],
            signal,
        }
    }
    pub(super) fn due(&self) -> Option<Instant> {
        self.settle.into_iter().chain(self.check).min()
    }
    /// An event (`bell`) only (re)arms the 3 s wait; the read itself returns what's connected
    /// and how many audio devices connected since the last read.
    pub(super) fn read(&mut self, bell: bool, now: Instant) -> Option<(Option<Earbuds>, u32)> {
        let woke = self.awake.swap(false, Ordering::AcqRel) || late(self.check, now);
        if bell || woke {
            // A stuck stack used the tries up; a read rings no bell, so this cannot loop.
            self.tries = 0;
        }
        if renew(woke, self.watchers.dead(), now - self.started) {
            self.watchers = Watchers::start(&self.signal);
            self.started = now;
        }
        let (settle, check, read) = arm(self.settle, self.check, bell, woke, now);
        (self.settle, self.check) = (settle, check);
        if !read {
            return None;
        }
        // Nothing shown cannot go stale: a stuck stack then holds the worker a third as long.
        let ask = if self.known.is_empty() { ASK / 3 } else { ASK };
        let from = Instant::now();
        // The lists get half: one that hangs must leave time to ask the known device itself.
        let (found, complete) = connected(from + ask / 2);
        let answers = candidates(&self.known, found, complete)
            .into_iter()
            .map(|(container, name)| (container, name, sound(container, from + ask)))
            .collect();
        let (shown, fresh, unsure) = merge(&self.known, answers);
        let unsure = unsure || !complete;
        self.known = shown;
        // From the end of the read: one that timed out has already used the wait up.
        self.check = again(!self.known.is_empty(), unsure, self.tries).map(|d| Instant::now() + d);
        self.tries = if unsure {
            self.tries.saturating_add(1)
        } else {
            0
        };
        let (primed, fresh) = count(self.primed, !unsure, fresh);
        self.primed = primed;
        Some((choose(&self.known), fresh))
    }
}

fn find(
    aqs: &HSTRING,
    props: &[&str],
    kind: DeviceInformationKind,
) -> Result<IAsyncOperation<DeviceInformationCollection>> {
    DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(aqs, &keys(props), kind)
}
fn until(
    op: IAsyncOperation<DeviceInformationCollection>,
    deadline: Instant,
) -> Result<DeviceInformationCollection> {
    crate::controls::within(op, deadline.saturating_duration_since(Instant::now()))
}
/// The paired devices Windows calls connected now, classic first; false: a list is missing.
fn connected(deadline: Instant) -> (Vec<(GUID, String)>, bool) {
    // Both start before the first wait, so they share the time.
    let lists = selectors().map(|aqs| {
        find(
            &aqs?,
            &[CONNECTED, CONTAINER],
            DeviceInformationKind::AssociationEndpoint,
        )
    });
    let (mut found, mut complete) = (vec![], true);
    for op in lists {
        let Ok(list) = op.and_then(|op| until(op, deadline)) else {
            complete = false;
            continue;
        };
        found.extend(list.into_iter().filter_map(|d| {
            let props = d.Properties().ok()?;
            value(&props, CONNECTED)?
                .GetBoolean()
                .ok()?
                .then_some((value(&props, CONTAINER)?.GetGuid().ok()?, d.Name().ok()?))
                .map(|(container, name)| (container, name.to_string()))
        }));
    }
    (found, complete)
}
/// The device nodes of one device.
fn nodes(container: GUID, deadline: Instant) -> Result<DeviceInformationCollection> {
    let aqs = HSTRING::from(format!("System.Devices.ContainerId:=\"{{{container:?}}}\""));
    find(
        &aqs,
        &[BATTERY, CLASS, PRESENT],
        DeviceInformationKind::Device,
    )
    .and_then(|op| until(op, deadline))
}
/// Whether a device has a present audio endpoint, and its battery level.
fn sound(container: GUID, deadline: Instant) -> Sound {
    let Ok(list) = nodes(container, deadline) else {
        return Sound::Unknown;
    };
    let mut sound = false;
    let mut level = None;
    for d in list {
        let Ok(props) = d.Properties() else { continue };
        sound |= has_sound(class(&props), present(&props));
        if let Some(b) = value(&props, BATTERY)
            .and_then(|v| v.GetUInt8().ok())
            .filter(|&b| b <= 100)
        {
            level = Some(level.map_or(b, |l: u8| l.max(b)))
        }
    }
    if sound { Sound::Yes(level) } else { Sound::No }
}
fn class(props: &IMapView<HSTRING, IInspectable>) -> Option<GUID> {
    value(props, CLASS)?.GetGuid().ok()
}
fn present(props: &IMapView<HSTRING, IInspectable>) -> Option<bool> {
    value(props, PRESENT)?.GetBoolean().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: GUID = GUID::from_u128(1);
    const B: GUID = GUID::from_u128(2);
    fn bud(container: GUID, name: &str, level: Option<u8>) -> Bud {
        Bud {
            container,
            name: name.into(),
            level,
        }
    }
    fn row(container: GUID) -> (GUID, String) {
        (container, "Headset".into())
    }
    /// One read, with the same sound answer for every device asked.
    fn step(
        known: &[Bud],
        found: Vec<(GUID, String)>,
        complete: bool,
        sound: Sound,
    ) -> (Vec<Bud>, u32, bool) {
        let asked = candidates(known, found, complete);
        merge(
            known,
            asked.into_iter().map(|d| (d.0, d.1, sound)).collect(),
        )
    }

    #[test]
    fn first_with_a_battery() {
        let e = choose(&[bud(A, "Speaker", None), bud(B, "WH-1000XM5", Some(70))]).expect("one");
        assert_eq!((e.name.as_str(), e.level), ("WH-1000XM5", Some(70)));
        assert_eq!(choose(&[bud(A, "Speaker", None)]).expect("one").level, None);
        assert!(choose(&[]).is_none());
    }
    #[test]
    fn a_device_windows_no_longer_lists_goes() {
        let known = [bud(A, "Headset", Some(70))];
        assert_eq!(
            step(&known, vec![], true, Sound::Yes(None)),
            (vec![], 0, false)
        );
    }
    #[test]
    fn connected_without_a_present_endpoint_goes() {
        let known = [bud(A, "Headset", Some(70))];
        assert_eq!(
            step(&known, vec![row(A)], true, Sound::No),
            (vec![], 0, false)
        );
    }
    #[test]
    fn two_endpoints_are_one_device() {
        let found = vec![row(A), (A, "LE Headset".into())];
        let (shown, fresh, _) = step(&[], found, true, Sound::Yes(Some(70)));
        assert_eq!((shown, fresh), (vec![bud(A, "Headset", Some(70))], 1));
    }
    #[test]
    fn a_known_device_is_not_new_after_a_resync() {
        let known = [bud(A, "Headset", Some(70))];
        let (shown, fresh, _) = step(&known, vec![row(A)], true, Sound::Yes(Some(60)));
        assert_eq!((shown, fresh), (vec![bud(A, "Headset", Some(60))], 0));
    }
    #[test]
    fn a_missed_connect_is_found_once() {
        let (shown, fresh, _) = step(&[], vec![row(A)], true, Sound::Yes(None));
        assert_eq!(fresh, 1);
        assert_eq!(step(&shown, vec![row(A)], true, Sound::Yes(None)).1, 0);
    }
    #[test]
    fn a_timeout_keeps_what_is_shown() {
        let known = [bud(A, "Headset", Some(70))];
        assert_eq!(
            step(&known, vec![row(A), row(B)], true, Sound::Unknown),
            (known.to_vec(), 0, true),
            "the new device waits for an answer"
        );
    }
    #[test]
    fn a_failed_list_still_checks_the_known_one() {
        let known = [bud(A, "Headset", Some(70))];
        assert_eq!(candidates(&known, vec![], false), vec![row(A)]);
        assert_eq!(candidates(&known, vec![row(A)], false), vec![row(A)]);
        assert!(candidates(&known, vec![], true).is_empty());
    }
    #[test]
    fn idle_asks_nothing() {
        assert_eq!(again(false, false, 0), None);
        assert_eq!(again(false, true, 2), None);
        assert_eq!(again(true, false, 0), Some(EVERY));
        assert_eq!(again(true, true, 2), Some(EVERY));
        for tries in 0..2 {
            assert_eq!(again(false, true, tries), Some(SETTLE));
            assert_eq!(again(true, true, tries), Some(SETTLE));
        }
    }
    #[test]
    fn an_event_is_read_three_seconds_later() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        assert_eq!(arm(None, None, true, false, t), (Some(at(3)), None, false));
        assert_eq!(
            arm(Some(at(3)), None, false, false, at(2)),
            (Some(at(3)), None, false)
        );
        assert_eq!(
            arm(Some(at(3)), None, false, false, at(3)),
            (None, None, true)
        );
        assert_eq!(arm(None, None, false, false, t), (None, None, false));
    }
    #[test]
    fn a_resume_waits_before_the_overdue_check() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        // The 60 s check was due at 0 s; the PC woke at 30 s.
        let (settle, check, read) = arm(None, Some(t), false, true, at(30));
        assert_eq!((settle, check, read), (Some(at(33)), Some(at(33)), false));
        assert_eq!(
            arm(settle, check, false, false, at(33)),
            (None, None, true),
            "one read for both"
        );
    }
    #[test]
    fn a_check_in_a_burst_leaves_the_settle_armed() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        assert_eq!(
            arm(Some(at(2)), Some(t), true, false, t),
            (Some(at(3)), None, true)
        );
    }
    #[test]
    fn a_bell_does_not_lose_the_check() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        assert_eq!(
            arm(None, Some(at(60)), true, false, at(10)),
            (Some(at(13)), Some(at(60)), false)
        );
        assert_eq!(
            arm(Some(at(13)), Some(at(60)), false, false, at(13)),
            (None, Some(at(60)), true)
        );
    }
    #[test]
    fn connected_at_start_is_not_new() {
        assert_eq!(count(false, true, 1), (true, 0), "the first sure read");
        assert_eq!(count(false, false, 1), (false, 0), "no answer yet");
        assert_eq!(count(true, true, 1), (true, 1));
        assert_eq!(count(true, false, 1), (true, 1));
    }
    #[test]
    fn sound_is_a_present_audio_endpoint() {
        const MEDIA: GUID = GUID::from_u128(0x4d36e96c_e325_11ce_bfc1_08002be10318);
        assert!(has_sound(Some(ENDPOINT), Some(true)));
        assert!(
            !has_sound(Some(ENDPOINT), Some(false)),
            "gone, still listed"
        );
        assert!(has_sound(Some(ENDPOINT), None), "no answer hides nothing");
        assert!(!has_sound(Some(MEDIA), Some(true)));
        assert!(!has_sound(None, Some(true)));
    }
    #[test]
    fn a_long_overdue_check_is_a_resume() {
        let check = Instant::now();
        let after = |s| late(Some(check), check + Duration::from_secs(s));
        assert!(!after(9) && after(10));
        assert!(!late(Some(check + EVERY), check), "not due yet");
        assert!(!late(None, check));
    }
    #[test]
    fn watchers_restart_but_never_in_a_loop() {
        let young = EVERY - Duration::from_secs(1);
        for (woke, dead) in [(true, false), (false, true), (true, true)] {
            assert!(renew(woke, dead, EVERY) && !renew(woke, dead, young));
        }
        assert!(!renew(false, false, EVERY));
    }

    /// Real machine, read-only. Prints counts and times, never a name or an id.
    #[test]
    #[ignore = "reads this machine's devices"]
    fn windows_answers() -> Result<()> {
        let _worker = crate::status::Worker::new()?;
        let from = Instant::now();
        let (found, complete) = connected(from + ASK);
        println!(
            "connected={} complete={complete} ms={}",
            found.len(),
            from.elapsed().as_millis()
        );
        let from = Instant::now();
        let aqs = HSTRING::from(format!("{CLASS}:=\"{{{ENDPOINT:?}}}\""));
        let op = find(&aqs, &[PRESENT], DeviceInformationKind::Device)?;
        let (mut yes, mut no, mut missing) = (0, 0, 0);
        for d in until(op, from + ASK)? {
            match present(&d.Properties()?) {
                Some(true) => yes += 1,
                Some(false) => no += 1,
                None => missing += 1,
            }
        }
        println!(
            "endpoints: present={yes} not_present={no} missing={missing} ms={}",
            from.elapsed().as_millis()
        );
        // Does the container of a paired device lead to its audio endpoints, connected or not?
        let mut paired: Vec<(GUID, bool)> = vec![];
        for aqs in selectors().into_iter().flatten() {
            let op = find(
                &aqs,
                &[CONNECTED, CONTAINER],
                DeviceInformationKind::AssociationEndpoint,
            )?;
            for d in until(op, Instant::now() + ASK)? {
                let props = d.Properties()?;
                let Some(container) = value(&props, CONTAINER).and_then(|v| v.GetGuid().ok())
                else {
                    continue;
                };
                let on = value(&props, CONNECTED).and_then(|v| v.GetBoolean().ok()) == Some(true);
                match paired.iter_mut().find(|p| p.0 == container) {
                    Some(p) => p.1 |= on,
                    None => paired.push((container, on)),
                }
            }
        }
        for (i, (container, on)) in paired.iter().enumerate() {
            let (mut endpoints, mut there, mut sound) = (0, 0, false);
            for d in nodes(*container, Instant::now() + ASK)? {
                let props = d.Properties()?;
                endpoints += u32::from(class(&props) == Some(ENDPOINT));
                there +=
                    u32::from(class(&props) == Some(ENDPOINT) && present(&props) == Some(true));
                sound |= has_sound(class(&props), present(&props));
            }
            println!(
                "paired {i}: connected={on} endpoints={endpoints} present={there} sound={sound}"
            );
        }
        Ok(())
    }
}
