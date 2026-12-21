# Windows adapters

Call status readers on an initialized worker. Respect denial and missing values.
Power reports unknown battery and AC flags explicitly. Wireless describes the
active internet profile. Radios include Bluetooth. Audio returns the default
render endpoint, master level and per-session process levels. Panel brightness uses WMI first and DDC for external monitors. ASUS CPU temperature
uses only the fixed V1 status query. No firmware write method is exposed.

Media returns a session manager. Use its sessions for transport and timeline
and now_playing for metadata and the thumbnail stream. Do not call transport
methods from preview. The listener checks existing consent only. toast_ids
never requests text. Do not log metadata, device IDs, paths or process lists.

Desktop provides work area, taskbar geometry, a title-free window list,
create/destroy/show/hide event generation and an owned DWM thumbnail. Pump
messages and drop subscriptions on the calling thread. Preview never reserves
work area. Storage checks whether two V2-only credential targets exist and
reads the SQLite schema version from a caller-approved local file on C.
No key export, generic SQL, installation or background probe.

Run cargo test -j 2 -p glass-sys -- --skip minimum_power_usage for synthetic
boundary checks. Permission denial and transient session changes need separate checks.

## Menu bar pilot

The preview uses one `glass_sys::pilot::Reader` for all icons. Create it
once when the preview starts. It sleeps on a channel between requests and
never changes hardware, asks for access or retrieves song metadata.

```rust,ignore
let mut reader = glass_sys::pilot::Reader::new()?;
reader.request()?;

// On an existing low-frequency status timer or relevant UI wake
if let Some(snapshot) = reader.try_take()? {
    update_status_icons(snapshot);
}
// Request a fresh reading when due or after a relevant device event
let accepted = reader.request()?;
```

Use one outstanding request. A request while busy or while an unread
response exists returns false. There is no backlog and no automatic refresh.
Use the host's existing status cadence, never a frame loop or busy wait.
A slow radio, media service or display can delay the entire snapshot.
Keep the last reading with an age indicator or show unknown if stale.
Do not spawn a second worker on timeout. BrokenPipe means the worker
exited. At shutdown, drop the reader or call `reader.shutdown()` and pass
the returned handle to a background thread for joining. Neither path waits
on the UI thread. An in-flight Windows call may finish before the worker exits.

| Snapshot field | Available | Offline | Unknown |
| --- | --- | --- | --- |
| battery | Percent, AC, actual charging, saver and time estimates, with optional readings | No battery installed | Read failed |
| wifi | Default internet profile is WLAN, with connectivity and optional signal bars | No default WLAN profile | Access or query failed |
| bluetooth | Radio on | Off or disabled | Missing radio or query failed |
| audio | Default multimedia render endpoint volume in percent and mute flag | Unused | Missing endpoint or query failed |
| media | Playing, paused, stopped, opened or changing | Closed or absent session | Access or query failed |
| brightness_percent | Active WMI panel or primary physical monitor, 0 through 100 | Unused | Unsupported or failed |

Ethernet or VPN can mask a Wi-Fi connection in the default profile. Offline
here describes the selected route. It does not establish radio power.
Use the charging bit for the bolt. AC alone includes plugged-in idle.
Brightness and volume zero are valid. No personal strings, process IDs,
per-app audio, device names, artwork or session handles cross the channel.

The opt-in release smoke command is
`cargo test --offline --locked -j 2 --release -p glass-sys pilot::tests::live_status -- --ignored --exact --nocapture`.
It requests one snapshot. It logs only six availability codes in table order.
1 means available, 0 offline and -1 unknown. It fails if every field is
unknown or no result arrives within 15 seconds.
