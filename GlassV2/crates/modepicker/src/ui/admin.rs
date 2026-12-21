//! Read inventory off the UI thread. Only known actions ever reach the helper.
use super::{
    Act, View,
    panel::{Row, row},
};
use crate::helper::{self, Action, Svc};

pub(super) const TABS: [(View, &str, ()); 3] = [
    (View::Services, "Services", ()),
    (View::Devices, "Devices", ()),
    (View::Dns, "DNS", ()),
];

const SERVICES: &str = r#"Get-Service -Name Audiosrv,Spooler,WSearch,wuauserv -ErrorAction SilentlyContinue | ForEach-Object { [pscustomobject]@{name=$_.Name;state=$_.Status.ToString()} } | ConvertTo-Json -Compress"#;
const DEVICES: &str = r#"Get-CimInstance Win32_PnPEntity -Filter "Present=True AND (PNPClass='Camera' OR PNPClass='Image' OR PNPClass='AudioEndpoint')" | Select-Object Name,DeviceID,ClassGuid,ConfigManagerErrorCode | ConvertTo-Json -Compress"#;
// No network names or IP addresses. An ambiguous default route gets no button.
const DNS: &str = r#"Get-NetIPConfiguration | Where-Object {$_.IPv4DefaultGateway -and $_.NetAdapter.Status -eq 'Up'} | Select-Object InterfaceIndex | ConvertTo-Json -Compress"#;

pub(super) fn read(v: View) -> Vec<Row> {
    let query = match v {
        View::Services => SERVICES,
        View::Devices => DEVICES,
        View::Dns => DNS,
        _ => return vec![],
    };
    let raw = crate::planner::sys::powershell(query, 7500).unwrap_or_default();
    parse(v, &raw)
}

// Audio endpoint IDs identify the data flow even on localized systems.
fn device_icon(class: &str, id: &str) -> char {
    if class.eq_ignore_ascii_case("{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}") {
        return '\u{e722}';
    }
    match id.rsplit('\\').next().unwrap_or("") {
        s if s.starts_with("{0.0.1.") => '\u{e720}',
        s if s.starts_with("{0.0.0.") => '\u{e767}',
        _ => '\u{e772}',
    }
}

fn parse(v: View, raw: &str) -> Vec<Row> {
    let Ok(data) = serde_json::from_str::<serde_json::Value>(raw) else {
        return vec![];
    };
    let items = data
        .as_array()
        .map_or(std::slice::from_ref(&data), Vec::as_slice);
    let mut rows = Vec::new();
    let mut add = |mut r: Row, label: &str, a: Action| {
        if helper::parse(&a.line()).as_ref() == Ok(&a) {
            r.estimate = Some(label.to_owned());
            rows.push(r.act(Act::AdminAsk(a)));
        }
    };
    for item in items {
        match v {
            View::Services => {
                let Some(id) = item["name"].as_str() else {
                    continue;
                };
                let name = match id {
                    "Audiosrv" => "Windows Audio",
                    "Spooler" => "Print Spooler",
                    "WSearch" => "Windows Search",
                    "wuauserv" => "Windows Update",
                    _ => continue,
                };
                if let Some(state) = item["state"].as_str() {
                    if state == "Running" {
                        add(
                            row('\u{e895}', name, state),
                            "Restart",
                            Action::Service(Svc::Restart, id.into()),
                        );
                    } else if state == "Stopped" {
                        add(
                            row('\u{e768}', name, state),
                            "Start",
                            Action::Service(Svc::Start, id.into()),
                        );
                    }
                }
            }
            View::Devices => {
                let (Some(id), Some(class), Some(name)) = (
                    item["DeviceID"].as_str(),
                    item["ClassGuid"].as_str(),
                    item["Name"].as_str(),
                ) else {
                    continue;
                };
                if !helper::device_class_ok(class)
                    || class.eq_ignore_ascii_case(helper::DISPLAY_CLASS)
                    || name.trim().is_empty()
                    || name.chars().any(|c| {
                        c.is_control()
                            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                    })
                {
                    continue;
                }
                let (on, status, verb) = match item["ConfigManagerErrorCode"].as_u64() {
                    Some(0) => (false, "Enabled", "Disable"),
                    Some(22) => (true, "Disabled", "Enable"),
                    _ => continue,
                };
                add(
                    row(
                        device_icon(class, id),
                        name.chars().take(90).collect::<String>(),
                        status,
                    ),
                    verb,
                    Action::Device(on, id.into()),
                );
            }
            View::Dns if items.len() == 1 => {
                let Some(idx) = item["InterfaceIndex"]
                    .as_u64()
                    .and_then(|i| u32::try_from(i).ok())
                else {
                    continue;
                };
                add(
                    row('\u{e895}', "Automatic", "From the network"),
                    "Restore",
                    Action::Dns(idx, None),
                );
                for (name, ip) in [
                    ("Cloudflare", [1, 1, 1, 1]),
                    ("Google", [8, 8, 8, 8]),
                    ("Quad9", [9, 9, 9, 9]),
                ] {
                    let address = std::net::IpAddr::from(ip);
                    add(
                        row('\u{e968}', name, address.to_string()),
                        "Select",
                        Action::Dns(idx, Some(address)),
                    );
                }
            }
            _ => {}
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admin_tools_only_confirm_valid_targets() {
        assert_eq!(
            device_icon("", r"SWD\MMDEVAPI\{0.0.1.00000000}.{id}"),
            '\u{e720}'
        );
        assert_eq!(
            device_icon("", r"SWD\MMDEVAPI\{0.0.0.00000000}.{id}"),
            '\u{e767}'
        );
        assert_eq!(
            device_icon("{CA3E7AB9-B4C3-4AE6-8251-579EF933890F}", "USB"),
            '\u{e722}'
        );
        let services = parse(
            View::Services,
            r#"[{"name":"Spooler","state":"Running"},{"name":"wuauserv","state":"Stopped"},{"name":"unexpected","state":"Running"}]"#,
        );
        assert_eq!(services.len(), 1);
        let devices = parse(
            View::Devices,
            r#"[{"Name":"Camera","ClassGuid":"{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}","DeviceID":"USB\\VID_001\\1","ConfigManagerErrorCode":22},{"Name":"Input","ClassGuid":"unknown","DeviceID":"USB\\VID_002\\1","ConfigManagerErrorCode":0}]"#,
        );
        assert_eq!(devices.len(), 1);
        assert!(matches!(
            devices[0].act,
            Some(Act::AdminAsk(Action::Device(true, _)))
        ));
        for id in [
            r"USB\\VID_001\\1 restart",
            r"USB\\VID_001\\1;bad",
            r"USB\\VID_001\\1|bad",
        ] {
            let payload = r#"{"Name":"Camera","ClassGuid":"{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}","DeviceID":"DEVICE","ConfigManagerErrorCode":0}"#.replace("DEVICE",id);
            assert!(parse(View::Devices, &payload).is_empty());
        }
        let dns = parse(View::Dns, r#"{"InterfaceIndex":12}"#);
        assert_eq!(dns.len(), 4);
        assert!(parse(View::Dns, r#"[{"InterfaceIndex":1},{"InterfaceIndex":2}]"#).is_empty());
        assert!(parse(View::Dns, r#"{"InterfaceIndex":0}"#).is_empty());
        for r in services.iter().chain(&devices).chain(&dns) {
            assert!(matches!(r.act, Some(Act::AdminAsk(_))));
        }
    }
}
