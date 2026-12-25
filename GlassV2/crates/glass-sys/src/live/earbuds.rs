//! Connected Bluetooth headphones / speakers and their battery (V1 Earbuds + Bluetooth.Watch).
//! Windows' Bluetooth device watcher says what is connected; 3 s after a change (a connect
//! comes in bursts and Windows reads the battery a moment later) the device's PnP nodes are
//! asked for their battery level, then every 60 s while one stays connected (V1's rates).
use super::{BLUETOOTH, Earbuds, Signal};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothDevice, BluetoothLEDevice},
        Enumeration::{
            DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
        },
    },
    Foundation::{IPropertyValue, TypedEventHandler},
    core::{GUID, HSTRING, IInspectable, Interface},
};
use windows_collections::{IIterable, IMapView};

const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";
const CLASS: &str = "System.Devices.ClassGuid";
// MEDIA and AudioEndpoint device classes: the container has sound.
const AUDIO: [GUID; 2] = [
    GUID::from_u128(0x4d36e96c_e325_11ce_bfc1_08002be10318),
    GUID::from_u128(0xc166523c_fe0c_4a94_a586_f1a80cfbbf3e),
];

/// V1: the first device with a known battery, else the first one.
pub(super) fn choose(devices: &[(String, Option<u8>)]) -> Option<Earbuds> {
    devices
        .iter()
        .find(|d| d.1.is_some())
        .or(devices.first())
        .map(|(name, level)| Earbuds {
            name: name.clone(),
            level: *level,
        })
}

#[derive(Default)]
struct Paired {
    names: HashMap<String, String>,
    on: HashSet<String>,
    boxes: HashMap<String, GUID>,
    listed: u8,
}
fn value(props: &IMapView<HSTRING, IInspectable>, key: &str) -> Option<IPropertyValue> {
    props.Lookup(&HSTRING::from(key)).ok()?.cast().ok()
}
fn seen(
    p: &Mutex<Paired>,
    id: String,
    name: Option<String>,
    props: IMapView<HSTRING, IInspectable>,
) -> bool {
    let Ok(mut p) = p.lock() else { return false };
    if let Some(g) = value(&props, CONTAINER).and_then(|v| v.GetGuid().ok()) {
        p.boxes.insert(id.clone(), g);
    }
    if let Some(n) = name {
        p.names.insert(id.clone(), n);
    }
    let Some(on) = value(&props, CONNECTED).and_then(|v| v.GetBoolean().ok()) else {
        return false;
    };
    if on {
        p.on.insert(id)
    } else {
        p.on.remove(&id)
    }
}

pub(super) struct Buds {
    paired: Arc<Mutex<Paired>>,
    watchers: Vec<DeviceWatcher>,
    next: Option<Instant>,
    known: HashSet<String>,
}
impl Buds {
    pub(super) fn new(signal: Arc<Signal>) -> Self {
        let paired = Arc::new(Mutex::new(Paired::default()));
        let mut watchers = vec![];
        let selectors = [
            BluetoothDevice::GetDeviceSelectorFromPairingState(true),
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
        ];
        for aqs in selectors.into_iter().flatten() {
            let props: Vec<HSTRING> = [CONNECTED, CONTAINER].map(HSTRING::from).into();
            let Ok(w) = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
                &aqs,
                &IIterable::<HSTRING>::from(props),
                DeviceInformationKind::AssociationEndpoint,
            ) else {
                continue;
            };
            let (p, s) = (paired.clone(), signal.clone());
            let _ = w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
                move |_, d| {
                    if let Some(d) = d.as_ref()
                        && let (Ok(id), Ok(props)) = (d.Id(), d.Properties())
                    {
                        seen(
                            &p,
                            id.to_string(),
                            d.Name().ok().map(|n| n.to_string()),
                            props,
                        );
                        s.mark(BLUETOOTH)
                    }
                    Ok(())
                },
            ));
            let (p, s) = (paired.clone(), signal.clone());
            let _ = w.Updated(
                &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
                    if let Some(u) = u.as_ref()
                        && let (Ok(id), Ok(props)) = (u.Id(), u.Properties())
                        && seen(&p, id.to_string(), None, props)
                    {
                        s.mark(BLUETOOTH)
                    }
                    Ok(())
                }),
            );
            let (p, s) = (paired.clone(), signal.clone());
            let _ = w.Removed(
                &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
                    if let Some(u) = u.as_ref()
                        && let Ok(id) = u.Id()
                        && let Ok(mut p) = p.lock()
                    {
                        let id = id.to_string();
                        p.names.remove(&id);
                        p.on.remove(&id);
                        p.boxes.remove(&id);
                        s.mark(BLUETOOTH)
                    }
                    Ok(())
                }),
            );
            let (p, s) = (paired.clone(), signal.clone());
            let _ = w.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
                if let Ok(mut p) = p.lock() {
                    p.listed += 1
                }
                s.mark(BLUETOOTH);
                Ok(())
            }));
            if w.Start().is_ok() {
                watchers.push(w)
            }
        }
        Self {
            paired,
            watchers,
            next: None,
            known: HashSet::new(),
        }
    }
    pub(super) fn due(&self) -> Option<Instant> {
        self.next
    }
    /// A watcher event only (re)arms the 3 s wait; the read itself returns what's connected
    /// and how many audio devices connected since the last read.
    pub(super) fn read(&mut self, event: bool, now: Instant) -> Option<(Option<Earbuds>, u32)> {
        if event {
            self.next = Some(now + Duration::from_secs(3));
            return None;
        }
        let (on, ready): (Vec<(String, String, GUID)>, bool) = {
            let p = self.paired.lock().ok()?;
            let list = p
                .on
                .iter()
                .filter_map(|id| Some((id.clone(), p.names.get(id)?.clone(), *p.boxes.get(id)?)))
                .collect();
            (list, p.listed as usize >= self.watchers.len())
        };
        let mut audio = vec![];
        let mut fresh = 0;
        let mut ids = HashSet::new();
        for (id, name, container) in on {
            if let Some(level) = battery(container) {
                if ready && !self.known.contains(&id) {
                    fresh += 1
                }
                ids.insert(id);
                audio.push((name, level));
            }
        }
        self.known = ids;
        self.next = (!audio.is_empty()).then(|| now + Duration::from_secs(60));
        Some((choose(&audio), fresh))
    }
}
/// For a Bluetooth audio device: Some(its battery level, if Windows has one). None: no sound.
fn battery(container: GUID) -> Option<Option<u8>> {
    let aqs = HSTRING::from(format!("System.Devices.ContainerId:=\"{{{container:?}}}\""));
    let props: Vec<HSTRING> = [BATTERY, CLASS].map(HSTRING::from).into();
    let query = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &aqs,
        &IIterable::<HSTRING>::from(props),
        DeviceInformationKind::Device,
    )
    .ok()?;
    // Every island source shares this worker: a stuck Bluetooth stack must not hold it.
    let list = crate::controls::within(query, Duration::from_secs(3)).ok()?;
    let mut sound = false;
    let mut level = None;
    for d in list {
        let Ok(props) = d.Properties() else { continue };
        sound |= value(&props, CLASS)
            .and_then(|v| v.GetGuid().ok())
            .is_some_and(|g| AUDIO.contains(&g));
        if let Some(b) = value(&props, BATTERY)
            .and_then(|v| v.GetUInt8().ok())
            .filter(|&b| b <= 100)
        {
            level = Some(level.map_or(b, |l: u8| l.max(b)))
        }
    }
    sound.then_some(level)
}
impl Drop for Buds {
    fn drop(&mut self) {
        for w in &self.watchers {
            let _ = w.Stop();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn first_with_a_battery() {
        let d = |n: &str, l| (n.to_string(), l);
        let e = super::choose(&[d("Speaker", None), d("WH-1000XM5", Some(70))]).expect("one");
        assert_eq!((e.name.as_str(), e.level), ("WH-1000XM5", Some(70)));
        assert_eq!(
            super::choose(&[d("Speaker", None)]).expect("one").level,
            None
        );
        assert!(super::choose(&[]).is_none());
    }
}
