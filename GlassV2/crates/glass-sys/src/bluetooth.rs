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
        one_row_each(&mut rows);
        rows.truncate(ROWS);
        rows
    }
}

/// One device, one row (V1). A device paired over both kinds of Bluetooth keeps the classic row,
/// the only one that connects from here. A nearby copy of a paired one goes: the same address, or
/// the LE side of a classic device, which often hides its address. A second one of the same model
/// stays, so it can be paired.
pub(crate) fn one_row_each(rows: &mut Vec<Item>) {
    let twin = |r: &Item, other: &Item| {
        let same = tail(&r.id) == tail(&other.id);
        let other_side = address(&r.id).is_none() && address(&other.id).is_some();
        other.paired
            && other.name == r.name
            && if r.paired {
                same && other_side
            } else {
                same || other_side || tail(&r.id).is_none()
            }
    };
    let all = rows.clone();
    rows.retain(|r| !all.iter().any(|other| other.id != r.id && twin(r, other)));
}
/// The device's own address, the end of "Bluetooth#Bluetooth<radio>-<device>" and of its LE twin.
fn tail(id: &str) -> Option<u64> {
    let hex = id.rsplit_once('-')?.1.replace(':', "");
    (hex.len() == 12)
        .then(|| u64::from_str_radix(&hex, 16).ok())
        .flatten()
}
/// The address of a classic Bluetooth device; None for Bluetooth LE.
fn address(id: &str) -> Option<u64> {
    tail(id.strip_prefix("Bluetooth#")?)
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
    let list = within(
        DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
            &aqs,
            &keys(&[BATTERY]),
            DeviceInformationKind::Device,
        )
        .ok()?,
        ASK,
    )
    .ok()?;
    list.into_iter()
        .filter_map(|d| prop::<u8>(&d.Properties().ok()?, BATTERY))
        .filter(|&b| b <= 100)
        .max()
}

/// The rows and who hears of them. Windows' first burst (every paired device, within a few ms)
/// goes out as one list; after that every change goes out at once.
struct Feed<F> {
    rows: Rows,
    open: bool,
    /// The page is gone: a battery read that comes back late says nothing.
    closed: bool,
    publish: F,
}
impl<F: Fn(Vec<Item>, bool)> Feed<F> {
    fn change(&mut self, f: impl FnOnce(&mut Rows) -> bool) {
        if f(&mut self.rows) && self.open && !self.closed {
            (self.publish)(self.rows.items(), false)
        }
    }
    /// The burst is in; `all`: Windows has finished looking.
    fn send(&mut self, all: bool) {
        self.open = true;
        if !self.closed {
            (self.publish)(self.rows.items(), all)
        }
    }
}
/// How long the first burst is collected.
const BURST: Duration = Duration::from_millis(50);
/// A running device watcher. Dropping it stops discovery (it costs radio time and battery).
pub(crate) struct Watch {
    watcher: DeviceWatcher,
    tokens: [i64; 4],
    close: Box<dyn Fn()>,
}
impl Watch {
    /// `publish` gets the whole list, and true once Windows has finished looking.
    pub(crate) fn start(publish: impl Fn(Vec<Item>, bool) + Send + 'static) -> Result<Self> {
        let feed = Arc::new(Mutex::new(Feed {
            rows: Rows::default(),
            open: false,
            closed: false,
            publish,
        }));
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &HSTRING::from(AQS),
            &keys(&[PAIRED, CONNECTED, CATEGORY, CONTAINER]),
            DeviceInformationKind::AssociationEndpoint,
        )?;
        // (Sent under the lock: two threads never pass each other with an older list.)
        let changed = {
            let feed = feed.clone();
            move |f: &dyn Fn(&mut Rows) -> bool| {
                if let Ok(mut feed) = feed.lock() {
                    feed.change(f)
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
                    a(&|rows| {
                        let changed = rows.put(
                            &id,
                            Some(name.clone()),
                            Some(prop(&props, PAIRED).unwrap_or(false)),
                            Some(connected),
                        );
                        rows.kind(&id, kind.clone(), container);
                        changed
                    });
                    // The row first: a battery query takes 10-20 ms.
                    if let Some(c) = container.filter(|_| connected) {
                        let level = device_battery(c);
                        a(&|rows| rows.battery(&id, level));
                    }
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
        let whole = feed.clone();
        let enumerated = watcher.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
            if let Ok(mut feed) = whole.lock() {
                feed.send(true)
            }
            Ok(())
        }))?;
        let own = feed.clone();
        let this = Self {
            watcher,
            tokens: [added, updated, removed, enumerated],
            close: Box::new(move || {
                if let Ok(mut feed) = own.lock() {
                    feed.closed = true
                }
            }),
        };
        this.watcher.Start()?;
        // (On the radios' own thread. Windows says it has finished only after 10 s and more.)
        std::thread::sleep(BURST);
        if let Ok(mut feed) = feed.lock()
            && !feed.open
        {
            feed.send(false)
        }
        Ok(this)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        (self.close)();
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
/// Connect (or disconnect) a paired device. Headphones and speakers connect through their Bluetooth
/// audio driver's documented one-shot reconnect (KSPROPERTY_ONESHOT_RECONNECT, what Windows' own
/// Settings uses); other devices connect from their own side, so those return E_NOTIMPL. Any
/// classic device disconnects; Bluetooth LE ones do neither from here.
pub(crate) fn connect(id: &str, on: bool, permit: &crate::controls::Permit) -> Result<()> {
    let device = address(id).ok_or(E_NOTIMPL)?;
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
    if on {
        let container = prop::<GUID>(&props, CONTAINER).ok_or(E_NOTIMPL)?;
        one_shot(container, permit)?;
    } else {
        permit.check()?;
        drop_link(device)?;
    }
    wait(id, on, Duration::from_secs(if on { 15 } else { 8 }))
}
/// Until Windows says the device's link is up (or down), or a time-out error.
fn wait(id: &str, on: bool, limit: Duration) -> Result<()> {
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
        let end = Instant::now() + limit;
        while device.ConnectionStatus()? != want {
            rx.recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_| ERROR_TIMEOUT.to_hresult())?;
        }
        Ok(())
    })();
    let _ = device.RemoveConnectionStatusChanged(token);
    result
}

#[link(name = "bthprops.cpl", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn BluetoothFindFirstRadio(params: *const u32, radio: *mut HANDLE) -> HANDLE;
    fn BluetoothFindRadioClose(find: HANDLE) -> i32;
}
/// Drop the whole link through the radio (V1 BtConnect.Drop); the device stays paired. The sound
/// driver's own one-shot disconnect leaves stereo connected on this PC (AMD's audio offload).
fn drop_link(address: u64) -> Result<()> {
    const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x41000c;
    if cfg!(test) {
        return Err(E_ACCESSDENIED.into());
    }
    // SAFETY: BLUETOOTH_FIND_RADIO_PARAMS is its own size alone (4). The find handle is closed at
    // once and the radio's after its one call, which reads the 8-byte address.
    unsafe {
        let mut radio = HANDLE::default();
        let find = BluetoothFindFirstRadio(&4, &mut radio);
        if find.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        BluetoothFindRadioClose(find);
        let result = windows::Win32::System::IO::DeviceIoControl(
            radio,
            IOCTL_BTH_DISCONNECT_DEVICE,
            Some((&raw const address).cast()),
            8,
            None,
            0,
            Some(&mut 0),
            None,
        );
        let _ = CloseHandle(radio);
        result
    }
}

// PKEY_Device_ContainerId
const CONTAINER_KEY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
    pid: 2,
};
/// Ask every Bluetooth audio filter of the device to reconnect. Ok when one took it.
fn one_shot(container: GUID, permit: &crate::controls::Permit) -> Result<()> {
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
                                Id: KSPROPERTY_ONESHOT_RECONNECT.0 as u32,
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
        S::Paired | S::AlreadyPaired => {
            // Windows usually connects new headphones itself; if not, they are asked once their
            // sound driver is in (V1). It is paired either way.
            if address(id).is_some() && wait(id, true, Duration::from_secs(6)).is_err() {
                let _ = connect(id, true, permit);
            }
            Ok(())
        }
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
    fn the_first_burst_is_one_list_and_nothing_after_it_waits() {
        let sent = Mutex::new(vec![]);
        let mut feed = Feed {
            rows: Rows::default(),
            open: false,
            closed: false,
            publish: |items: Vec<Item>, all| sent.lock().expect("list").push((items.len(), all)),
        };
        let add = |id: &'static str| {
            move |r: &mut Rows| r.put(id, Some(id.into()), Some(true), Some(false))
        };
        // Windows' burst, with no event after it: still sent.
        feed.change(add("a"));
        feed.change(add("b"));
        assert!(sent.lock().expect("list").is_empty());
        feed.send(false);
        // A change in the first second, before Windows has finished looking.
        feed.change(add("c"));
        feed.change(add("c")); // nothing new
        feed.send(true);
        assert_eq!(
            *sent.lock().expect("list"),
            [(2, false), (3, false), (3, true)]
        );
        // The page closed while a battery was read: nothing more goes out.
        feed.closed = true;
        feed.change(add("d"));
        feed.send(true);
        assert_eq!(sent.lock().expect("list").len(), 3);
    }
    #[test]
    fn one_row_per_device_and_its_address() {
        // V1's made-up ids.
        let classic = "Bluetooth#Bluetooth8c:17:59:aa:bb:cc-ac:80:0a:12:34:56";
        let le = "BluetoothLE#BluetoothLE8c:17:59:aa:bb:cc-ac:80:0a:12:34:56";
        assert_eq!(
            (address(classic), address(le)),
            (Some(0xAC800A123456), None)
        );
        assert_eq!(address("Bluetooth#Bluetoothx"), None);
        let mut r = Rows::default();
        let mut put = |id: &str, name: &str, paired| {
            r.put(id, Some(name.into()), Some(paired), Some(false));
            r.items().into_iter().map(|i| i.id).collect::<Vec<_>>()
        };
        assert_eq!(put(le, "Buds", true), [le]);
        assert_eq!(
            put(classic, "Buds", true),
            [classic],
            "the one that connects"
        );
        assert_eq!(put("near", "Buds", false), [classic], "a nearby copy");
        // Two of the same model are two devices.
        let second = "Bluetooth#Bluetooth8c:17:59:aa:bb:cc-ac:80:0a:12:34:57";
        assert_eq!(put(second, "Buds", true), [classic, second]);
        assert_eq!(put("far", "Radio", false).len(), 3);
        // A second one of a model already paired shows, to be paired; the LE side of a paired
        // classic one, under an address of its own, does not.
        let third = "Bluetooth#Bluetooth8c:17:59:aa:bb:cc-ac:80:0a:12:34:58";
        assert!(put(third, "Buds", false).contains(&third.into()));
        let side = "BluetoothLE#BluetoothLE8c:17:59:aa:bb:cc-5e:80:0a:12:34:59";
        assert!(!put(side, "Buds", false).contains(&side.into()));
        let pads =
            [1, 2].map(|n| format!("BluetoothLE#BluetoothLE8c:17:59:aa:bb:cc-ac:80:0a:0:0:0{n}"));
        let pads = pads.map(|p| p.replace(":0:0:0", ":00:00:0"));
        put(&pads[0], "Pad", true);
        assert!(
            pads.iter()
                .all(|p| put(p, "Pad", *p == pads[0]).contains(p))
        );
    }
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
