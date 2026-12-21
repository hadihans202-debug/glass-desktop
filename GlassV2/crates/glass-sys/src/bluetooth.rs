//! Bluetooth devices while the Bluetooth page is open, and connect, disconnect and pair.
//! Never log or persist device names.
use crate::{controls::within, panel_data::Item};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice},
        Enumeration::*,
    },
    Foundation::{IReference, TypedEventHandler},
    Win32::{
        Foundation::*,
        Media::{Audio::*, KernelStreaming::*},
        System::Com::{StructuredStorage::*, *},
    },
    core::{GUID, HSTRING, Interface, Result, RuntimeType},
};
use windows_collections::{IIterable, IMapView};

const PAIRED: &str = "System.Devices.Aep.IsPaired";
const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const NAME: &str = "System.ItemNameDisplay";
const CATEGORY: &str = "System.Devices.Aep.Category";
// Classic Bluetooth and Bluetooth LE association endpoints, paired and nearby.
const AQS: &str = r#"System.Devices.Aep.ProtocolId:="{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}" OR System.Devices.Aep.ProtocolId:="{bb7bb05e-5972-42b5-94fc-76eaa7084d49}""#;
const ROWS: usize = 64;

/// What the menu shows of one device. Fields left `None` by an update keep their value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    /// Windows' category words ("Input.Gaming.Gamepad"), for the row's glyph.
    pub kind: String,
    /// The device's container (its battery is read from there while connected).
    pub container: Option<GUID>,
    /// Battery % the device reports (V1's Bluetooth menu), read when it connects.
    pub battery: Option<u8>,
}
/// Devices heard since the page opened, in the order first heard, so rows don't jump under the pointer.
#[derive(Default)]
pub(crate) struct Rows {
    order: Vec<String>,
    seen: HashMap<String, Seen>,
}
impl Rows {
    /// Apply one watcher event. True when the visible list changed (unnamed devices are hidden).
    pub(crate) fn put(
        &mut self,
        id: &str,
        name: Option<String>,
        paired: Option<bool>,
        connected: Option<bool>,
    ) -> bool {
        let old = self.seen.get(id).cloned();
        let Some(mut new) = old
            .clone()
            .or_else(|| name.as_ref().map(|_| Seen::default()))
        else {
            return false; // an update for a device never added
        };
        if let Some(n) = name {
            new.name = n.trim().to_owned();
        }
        new.paired = paired.unwrap_or(new.paired);
        new.connected = connected.unwrap_or(new.connected);
        if old.is_none() {
            self.order.push(id.to_owned());
        }
        let visible = |s: &Option<Seen>| s.as_ref().is_some_and(|s| !s.name.is_empty());
        let changed = old.as_ref() != Some(&new) && (visible(&old) || !new.name.is_empty());
        self.seen.insert(id.to_owned(), new);
        changed
    }
    pub(crate) fn kind(&mut self, id: &str, kind: String, container: Option<GUID>) {
        if let Some(s) = self.seen.get_mut(id) {
            s.kind = kind;
            s.container = container.or(s.container);
        }
    }
    /// The container to read a battery from: only for a connected device.
    pub(crate) fn wants_battery(&self, id: &str) -> Option<GUID> {
        self.seen.get(id).filter(|s| s.connected)?.container
    }
    pub(crate) fn battery(&mut self, id: &str, level: Option<u8>) -> bool {
        self.seen.get_mut(id).is_some_and(|s| {
            let changed = s.battery != level;
            s.battery = level;
            changed && !s.name.is_empty()
        })
    }
    pub(crate) fn remove(&mut self, id: &str) -> bool {
        self.order.retain(|v| v != id);
        self.seen.remove(id).is_some_and(|s| !s.name.is_empty())
    }
    /// Connected first, then paired, then nearby; each group in first-heard order.
    pub(crate) fn items(&self) -> Vec<Item> {
        let mut rows: Vec<Item> = self
            .order
            .iter()
            .filter_map(|id| {
                let s = self.seen.get(id).filter(|s| !s.name.is_empty())?;
                Some(Item {
                    id: id.clone(),
                    name: s.name.clone(),
                    connected: s.connected,
                    // (Wi-Fi rows' signal; a Bluetooth row's battery, while connected)
                    level: s.battery.filter(|_| s.connected),
                    paired: s.paired,
                    icon: crate::panel_data::device_icon(&format!("{} {}", s.kind, s.name)),
                    ..Default::default()
                })
            })
            .collect();
        rows.sort_by_key(|r| (!r.connected, !r.paired));
        rows.truncate(ROWS);
        rows
    }
}

fn prop<T: RuntimeType + 'static>(
    map: &IMapView<HSTRING, windows_core::IInspectable>,
    key: &str,
) -> Option<T> {
    map.Lookup(&HSTRING::from(key))
        .ok()?
        .cast::<IReference<T>>()
        .ok()?
        .Value()
        .ok()
}
/// System.Devices.Aep.Category is a string list: join it into words.
fn category(map: &IMapView<HSTRING, windows_core::IInspectable>) -> String {
    (|| {
        let value = map
            .Lookup(&HSTRING::from(CATEGORY))
            .ok()?
            .cast::<windows::Foundation::IPropertyValue>()
            .ok()?;
        let mut list = windows_core::Array::<HSTRING>::new();
        value.GetStringArray(&mut list).ok()?;
        Some(
            list.iter()
                .map(|s| s.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
        )
    })()
    .unwrap_or_default()
}
fn keys(names: &[&str]) -> IIterable<HSTRING> {
    names
        .iter()
        .map(|n| HSTRING::from(*n))
        .collect::<Vec<_>>()
        .into()
}
/// The battery % a device's container reports (DEVPKEY_Bluetooth_Battery, as earbuds.rs), if any.
fn device_battery(container: GUID) -> Option<u8> {
    const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";
    let aqs = HSTRING::from(format!("System.Devices.ContainerId:=\"{{{container:?}}}\""));
    let list = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &aqs,
        &keys(&[BATTERY]),
        DeviceInformationKind::Device,
    )
    .ok()?
    .join()
    .ok()?;
    list.into_iter()
        .filter_map(|d| prop::<u8>(&d.Properties().ok()?, BATTERY))
        .filter(|&b| b <= 100)
        .max()
}

/// A running device watcher. Dropping it stops discovery (it costs radio time and battery).
pub(crate) struct Watch {
    watcher: DeviceWatcher,
    tokens: [i64; 4],
}
impl Watch {
    pub(crate) fn start(publish: impl Fn(Vec<Item>) + Send + Sync + 'static) -> Result<Self> {
        let rows = Arc::new(Mutex::new(Rows::default()));
        let publish = Arc::new(publish);
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &HSTRING::from(AQS),
            &keys(&[PAIRED, CONNECTED, CATEGORY, CONTAINER]),
            DeviceInformationKind::AssociationEndpoint,
        )?;
        // The paired burst goes out as one list once enumerated (or after a second, if Windows is slow).
        let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let started = Instant::now();
        let changed = {
            let (rows, publish, ready) = (rows.clone(), publish.clone(), ready.clone());
            move |f: &dyn Fn(&mut Rows) -> bool| {
                let Ok(mut r) = rows.lock() else { return };
                if f(&mut r)
                    && (ready.load(std::sync::atomic::Ordering::Acquire)
                        || started.elapsed() > Duration::from_secs(1))
                {
                    let items = r.items();
                    drop(r);
                    publish(items)
                }
            }
        };
        let (a, u, r) = (changed.clone(), changed.clone(), changed);
        let added = watcher.Added(&TypedEventHandler::new(
            move |_, info: windows_core::Ref<DeviceInformation>| {
                if let Some(info) = info.as_ref() {
                    let props = info.Properties()?;
                    let (id, name) = (info.Id()?.to_string_lossy(), info.Name()?.to_string_lossy());
                    let kind = category(&props);
                    let container = prop::<GUID>(&props, CONTAINER);
                    let connected = prop(&props, CONNECTED).unwrap_or(false);
                    let level = container.filter(|_| connected).and_then(device_battery);
                    a(&|rows| {
                        let changed = rows.put(
                            &id,
                            Some(name.clone()),
                            Some(prop(&props, PAIRED).unwrap_or(false)),
                            Some(connected),
                        );
                        rows.kind(&id, kind.clone(), container);
                        rows.battery(&id, level) | changed
                    });
                }
                Ok(())
            },
        ))?;
        let updated = watcher.Updated(&TypedEventHandler::new(
            move |_, update: windows_core::Ref<DeviceInformationUpdate>| {
                if let Some(update) = update.as_ref() {
                    let props = update.Properties()?;
                    let id = update.Id()?.to_string_lossy();
                    let name = prop::<HSTRING>(&props, NAME).map(|n| n.to_string_lossy());
                    let (paired, connected) = (prop(&props, PAIRED), prop(&props, CONNECTED));
                    let container = std::cell::Cell::new(None);
                    u(&|rows| {
                        let changed = rows.put(&id, name.clone(), paired, connected);
                        container.set(rows.wants_battery(&id));
                        changed
                    });
                    // Connected again: its level now (a device query, outside the lock).
                    if connected == Some(true)
                        && let Some(c) = container.get()
                    {
                        let level = device_battery(c);
                        u(&|rows| rows.battery(&id, level));
                    }
                }
                Ok(())
            },
        ))?;
        let removed = watcher.Removed(&TypedEventHandler::new(
            move |_, update: windows_core::Ref<DeviceInformationUpdate>| {
                if let Some(update) = update.as_ref() {
                    let id = update.Id()?.to_string_lossy();
                    r(&|rows| rows.remove(&id));
                }
                Ok(())
            },
        ))?;
        let enumerated = watcher.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
            ready.store(true, std::sync::atomic::Ordering::Release);
            if let Ok(r) = rows.lock() {
                let items = r.items();
                drop(r);
                publish(items)
            }
            Ok(())
        }))?;
        let this = Self {
            watcher,
            tokens: [added, updated, removed, enumerated],
        };
        this.watcher.Start()?;
        Ok(this)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let w = &self.watcher;
        // Throws when the watcher already stopped by itself (radio off): nothing to undo.
        let _ = w.Stop();
        let _ = w.RemoveAdded(self.tokens[0]);
        let _ = w.RemoveUpdated(self.tokens[1]);
        let _ = w.RemoveRemoved(self.tokens[2]);
        let _ = w.RemoveEnumerationCompleted(self.tokens[3]);
    }
}

const ASK: Duration = Duration::from_secs(3);
/// Connect (or disconnect) a paired device. Headphones and speakers go through their Bluetooth audio
/// driver's documented one-shot reconnect (KSPROPERTY_ONESHOT_RECONNECT, what Windows' own Settings
/// uses); other devices connect from their own side, so those return E_NOTIMPL.
pub(crate) fn connect(id: &str, on: bool, permit: &crate::controls::Permit) -> Result<()> {
    let info = within(
        DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(
            &HSTRING::from(id),
            &keys(&[CONTAINER, CONNECTED]),
            DeviceInformationKind::AssociationEndpoint,
        )?,
        ASK,
    )?;
    let props = info.Properties()?;
    if prop::<bool>(&props, CONNECTED) == Some(on) {
        return Ok(());
    }
    let container = prop::<GUID>(&props, CONTAINER).ok_or(E_NOTIMPL)?;
    let property = if on {
        KSPROPERTY_ONESHOT_RECONNECT
    } else {
        KSPROPERTY_ONESHOT_DISCONNECT
    };
    one_shot(container, property, permit)?;
    // Subscribe before the first status check, so no change is missed.
    let device = within(BluetoothDevice::FromIdAsync(&HSTRING::from(id))?, ASK)?;
    let want = if on {
        BluetoothConnectionStatus::Connected
    } else {
        BluetoothConnectionStatus::Disconnected
    };
    let (tx, rx) = mpsc::channel();
    let token = device.ConnectionStatusChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tx.send(());
        Ok(())
    }))?;
    let result = (|| {
        let end = Instant::now() + Duration::from_secs(if on { 15 } else { 8 });
        while device.ConnectionStatus()? != want {
            rx.recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_| ERROR_TIMEOUT.to_hresult())?;
        }
        Ok(())
    })();
    let _ = device.RemoveConnectionStatusChanged(token);
    result
}

// PKEY_Device_ContainerId
const CONTAINER_KEY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
    pid: 2,
};
/// Ask every Bluetooth audio filter of the device for the one-shot. Ok when one took it.
fn one_shot(
    container: GUID,
    property: KSPROPERTY_BTAUDIO,
    permit: &crate::controls::Permit,
) -> Result<()> {
    // SAFETY: COM is initialized on this worker. Each property value is cleared and each
    // COM-allocated id freed before the next endpoint; no interface outlives this call.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        // Every state: a switched-off headset's endpoints are "unplugged".
        let all = devices.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))?;
        let mut filters: Vec<String> = vec![];
        for i in 0..all.GetCount()?.min(256) {
            let Ok(endpoint) = all.Item(i) else { continue };
            let Ok(mut value) = endpoint
                .OpenPropertyStore(STGM_READ)
                .and_then(|s| s.GetValue(&CONTAINER_KEY))
            else {
                continue;
            };
            let same = PropVariantToGUID(&value).is_ok_and(|g| g == container);
            PropVariantClear(&mut value)?;
            if !same {
                continue;
            }
            let Ok(topology) = endpoint.Activate::<IDeviceTopology>(CLSCTX_ALL, None) else {
                continue;
            };
            for k in 0..topology.GetConnectorCount().unwrap_or(0).min(16) {
                let Ok(peer) = topology
                    .GetConnector(k)
                    .and_then(|c| c.GetDeviceIdConnectedTo())
                else {
                    continue;
                };
                let text = peer.to_string();
                CoTaskMemFree(Some(peer.0.cast()));
                let Ok(text) = text else { continue };
                // bthenum: stereo; bthhfenum: hands-free; topologybt: Windows' audio offload path.
                let low = text.to_lowercase();
                if ["bthenum", "bthhfenum", r"\topologybt"]
                    .iter()
                    .any(|m| low.contains(m))
                    && !filters.contains(&text)
                {
                    filters.push(text)
                }
            }
        }
        if filters.is_empty() {
            return Err(E_NOTIMPL.into());
        }
        permit.check()?;
        let mut result = Err(E_FAIL.into());
        for filter in &filters {
            let asked = devices
                .GetDevice(&HSTRING::from(filter))
                .and_then(|f| f.Activate::<IKsControl>(CLSCTX_ALL, None))
                .and_then(|ks| {
                    let p = KSIDENTIFIER {
                        Anonymous: KSIDENTIFIER_0 {
                            Anonymous: KSIDENTIFIER_0_0 {
                                Set: KSPROPSETID_BtAudio,
                                Id: property.0 as u32,
                                Flags: KSPROPERTY_TYPE_GET,
                            },
                        },
                    };
                    let mut got = 0;
                    ks.KsProperty(
                        &p,
                        size_of::<KSIDENTIFIER>() as u32,
                        std::ptr::null_mut(),
                        0,
                        &mut got,
                    )
                });
            if asked.is_ok() {
                result = Ok(());
            }
        }
        result
    }
}

/// Pair a nearby device that only asks "pair?" (most headphones, speakers, mice). Devices that need
/// a PIN or code comparison return E_NOTIMPL: Windows Settings shows those codes.
pub(crate) fn pair(id: &str, permit: &crate::controls::Permit) -> Result<()> {
    let info = within(
        DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(
            &HSTRING::from(id),
            &keys(&[]),
            DeviceInformationKind::AssociationEndpoint,
        )?,
        ASK,
    )?;
    let pairing = info.Pairing()?;
    if pairing.IsPaired()? {
        return Ok(());
    }
    if !pairing.CanPair()? {
        return Err(E_NOTIMPL.into());
    }
    let custom = pairing.Custom()?;
    let token = custom.PairingRequested(&TypedEventHandler::new(
        |_, args: windows_core::Ref<DevicePairingRequestedEventArgs>| {
            if let Some(a) = args.as_ref()
                && a.PairingKind()? == DevicePairingKinds::ConfirmOnly
            {
                a.Accept()?;
            }
            Ok(())
        },
    ))?;
    let result = permit.check().and_then(|_| {
        within(
            custom.PairAsync(DevicePairingKinds::ConfirmOnly)?,
            Duration::from_secs(30),
        )
    });
    let _ = custom.RemovePairingRequested(token);
    use DevicePairingResultStatus as S;
    match result?.Status()? {
        S::Paired | S::AlreadyPaired => Ok(()),
        S::RequiredHandlerNotRegistered | S::NoSupportedProfiles | S::AuthenticationNotAllowed => {
            Err(E_NOTIMPL.into())
        }
        S::AuthenticationTimeout => Err(ERROR_TIMEOUT.to_hresult().into()),
        _ => Err(E_FAIL.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_merge_watcher_events() {
        let mut r = Rows::default();
        // A nameless LE beacon stays hidden until its name arrives.
        assert!(!r.put("le", Some(String::new()), Some(false), Some(false)));
        assert!(r.items().is_empty());
        assert!(r.put("kb", Some("Keyboard".into()), Some(true), Some(false)));
        assert!(r.put("le", Some(" Speaker ".into()), None, None));
        assert!(r.put("hp", Some("Headphones".into()), Some(true), Some(false)));
        // Signal-only updates change nothing visible.
        assert!(!r.put("le", None, None, None));
        // An update for a device never added is ignored.
        assert!(!r.put("ghost", None, Some(true), Some(true)));
        let names = |r: &Rows| r.items().into_iter().map(|i| i.name).collect::<Vec<_>>();
        assert_eq!(names(&r), ["Keyboard", "Headphones", "Speaker"]);
        assert!(r.put("hp", None, None, Some(true)));
        assert_eq!(names(&r), ["Headphones", "Keyboard", "Speaker"]);
        let hp = &r.items()[0];
        assert!(hp.connected && hp.paired && hp.id == "hp");
        assert!(r.put("le", None, Some(true), None));
        assert!(r.items()[2].paired);
        // The category picks the glyph; without one, the name does.
        r.kind("le", "Input.Gaming.Gamepad".into(), None);
        r.kind("ghost", "Input.Mouse".into(), None);
        // Battery: only a connected device with a container asks, and the row shows it while connected.
        let c = GUID::from_u128(7);
        r.kind("hp", "Audio".into(), Some(c));
        r.kind("le", "Input.Gaming.Gamepad".into(), Some(c));
        assert_eq!(
            (r.wants_battery("hp"), r.wants_battery("le")),
            (Some(c), None)
        );
        assert!(r.battery("hp", Some(80)) && !r.battery("hp", Some(80)));
        assert_eq!(r.items()[0].level, Some(80));
        r.put("hp", None, None, Some(false));
        assert_eq!(
            r.items()
                .iter()
                .find(|i| i.id == "hp")
                .and_then(|i| i.level),
            None
        );
        r.put("hp", None, None, Some(true));
        r.kind("hp", "Audio.Headphones".into(), None);
        let icons: Vec<_> = r.items().into_iter().map(|i| (i.name, i.icon)).collect();
        assert_eq!(
            icons,
            [
                ("Headphones".into(), '\u{e7f6}'),
                ("Speaker".into(), '\u{e7fc}'),
                ("Keyboard".into(), '\u{e765}')
            ]
        );
        assert!(r.remove("kb"));
        assert!(!r.remove("kb"));
        assert_eq!(names(&r), ["Headphones", "Speaker"]);
        for i in 0..100 {
            r.put(
                &i.to_string(),
                Some(format!("d{i}")),
                Some(false),
                Some(false),
            );
        }
        assert_eq!(r.items().len(), ROWS);
    }
}
