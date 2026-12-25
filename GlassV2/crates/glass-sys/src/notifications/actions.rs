//! Read only the already-permitted toast's actions. Payload and input stay in memory.
mod registration;
use super::Id;
use registration::registered;
use std::{
    ffi::{CString, c_char, c_void},
    ptr::{null, null_mut},
};
use windows::{
    Data::Xml::Dom::*,
    Win32::{System::Com::*, UI::Notifications::*},
    core::{HSTRING, Interface, PCWSTR, Result, h, w},
};
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub input: Option<String>,
    args: String,
    activation: String,
}
impl Button {
    pub(super) fn fixture(label: &str, reply: bool) -> Self {
        Self {
            label: label.into(),
            input: reply.then(|| "text".into()),
            ..Default::default()
        }
    }
}
#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        file: *const c_char,
        db: *mut *mut c_void,
        flags: i32,
        vfs: *const c_char,
    ) -> i32;
    fn sqlite3_close(db: *mut c_void) -> i32;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: i32,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> i32;
    fn sqlite3_step(stmt: *mut c_void) -> i32;
    fn sqlite3_column_bytes(stmt: *mut c_void, col: i32) -> i32;
    fn sqlite3_column_blob(stmt: *mut c_void, col: i32) -> *const u8;
    fn sqlite3_finalize(stmt: *mut c_void) -> i32;
}
// Phone Link registers mirrored app aliases under its package. The listener
// returns the main app ID instead. Still require exact toast ID and arrival ticks.
fn same_sender(owner: &str, app: &str) -> bool {
    owner.eq_ignore_ascii_case(app)
        || [owner, app].iter().all(|s| {
            s.split_once('!').is_some_and(|(family, id)| {
                !id.is_empty() && family.eq_ignore_ascii_case("Microsoft.YourPhone_8wekyb3d8bbwe")
            })
        })
}
fn payload(id: Id, app: &str) -> Option<String> {
    let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join(r"Microsoft\Windows\Notifications\wpndatabase.db");
    let file = CString::new(path.to_str()?).ok()?;
    let query=CString::new(format!("SELECT n.Payload,h.PrimaryId FROM Notification n JOIN NotificationHandler h ON n.HandlerId=h.RecordId WHERE n.Id={} AND n.ArrivalTime={} AND n.Type='toast'",id.0,id.1)).ok()?;
    let (mut db, mut stmt) = (null_mut(), null_mut());
    // SAFETY: fixed read-only query parameterized only by an unsigned integer. All
    // strings are copied from the current row before finalizing and closing.
    unsafe {
        let result = if sqlite3_open_v2(file.as_ptr(), &mut db, 1, null()) == 0
            && sqlite3_prepare_v2(db, query.as_ptr(), -1, &mut stmt, null_mut()) == 0
            && sqlite3_step(stmt) == 100
        {
            let column = |i| {
                let p = sqlite3_column_blob(stmt, i);
                let n = sqlite3_column_bytes(stmt, i);
                if p.is_null() || !(1..=65536).contains(&n) {
                    return None;
                }
                std::str::from_utf8(std::slice::from_raw_parts(p, n as usize))
                    .ok()
                    .map(str::to_owned)
            };
            let owner = column(1);
            if owner.is_some_and(|v| same_sender(&v, app)) {
                column(0)
            } else {
                None
            }
        } else {
            None
        };
        if !stmt.is_null() {
            sqlite3_finalize(stmt);
        }
        if !db.is_null() {
            sqlite3_close(db);
        }
        result
    }
}
fn document(xml: &str) -> Result<XmlDocument> {
    // A short-lived worker can be the last COM apartment. Never reuse an
    // activation factory from an apartment that has already shut down.
    fn activate<T: windows::core::RuntimeName + Interface>() -> Result<T> {
        // SAFETY: the caller initialized COM and the class name is a static
        // Windows type, never input from the toast or app manifest.
        unsafe { windows::Win32::System::WinRT::RoActivateInstance(&HSTRING::from(T::NAME))? }
            .cast()
    }
    let settings = activate::<XmlLoadSettings>()?;
    settings.SetMaxElementDepth(64)?;
    settings.SetProhibitDtd(true)?;
    settings.SetResolveExternals(false)?;
    let doc = activate::<XmlDocument>()?;
    doc.LoadXmlWithSettings(
        &HSTRING::from(xml.trim_start_matches('\u{feff}')),
        &settings,
    )?;
    Ok(doc)
}
fn parse(xml: &str) -> Result<Vec<Button>> {
    let doc = document(xml)?;
    let nodes = doc.SelectNodes(h!("/toast/actions/input[@type='text']"))?;
    let mut inputs = Vec::new();
    for i in 0..nodes.Length()?.min(8) {
        let id = nodes
            .Item(i)?
            .cast::<XmlElement>()?
            .GetAttribute(h!("id"))?
            .to_string_lossy();
        if !id.is_empty() {
            inputs.push(id);
        }
    }
    let actions = doc.SelectNodes(h!("/toast/actions/action"))?;
    let mut result = vec![];
    for i in 0..actions.Length()?.min(8) {
        let e = actions.Item(i)?.cast::<XmlElement>()?;
        let attr = |k: &str| {
            e.GetAttribute(&HSTRING::from(k))
                .map(|v| v.to_string_lossy())
                .unwrap_or_default()
        };
        if attr("placement") == "contextMenu" || attr("activationType") == "system" {
            continue;
        }
        let args = attr("arguments");
        let label = attr("content");
        let hint = attr("hint-inputId");
        let reply = if !hint.is_empty() {
            let Some(id) = inputs.iter().find(|id| **id == hint) else {
                continue;
            };
            Some(id.clone())
        } else if matches!(label.to_lowercase().as_str(), "reply" | "send") {
            let [id] = inputs.as_slice() else {
                continue;
            };
            Some(id.clone())
        } else {
            None
        };
        if !args.is_empty() && (!label.is_empty() || reply.is_some()) {
            result.push(Button {
                label: if reply.is_some() {
                    "Reply".into()
                } else {
                    label.chars().take(48).collect()
                },
                args,
                input: reply,
                activation: attr("activationType"),
            })
        }
    }
    result.sort_by_key(|b| b.input.is_none());
    Ok(result)
}
/// Whether the toast says it needs an answer: a call, an alarm or a reminder.
fn urgent_scenario(xml: &str) -> Result<bool> {
    let root = document(xml)?
        .SelectSingleNode(h!("/toast"))?
        .cast::<XmlElement>()?;
    let scenario = root.GetAttribute(h!("scenario"))?.to_string_lossy();
    Ok(["incomingCall", "alarm", "reminder"]
        .iter()
        .any(|s| scenario.eq_ignore_ascii_case(s)))
}
/// Use a toast's own launch arguments only on an explicit click. No text or arguments on disk.
fn target(xml: &str) -> Result<Button> {
    let root = document(xml)?
        .SelectSingleNode(h!("/toast"))?
        .cast::<XmlElement>()?;
    Ok(Button {
        args: root.GetAttribute(h!("launch"))?.to_string_lossy(),
        activation: root
            .GetAttribute(h!("activationType"))?
            .to_string_lossy()
            .to_ascii_lowercase(),
        ..Default::default()
    })
}
pub fn open(id: Id, app: &str) -> bool {
    let Ok(_worker) = crate::status::Worker::new() else {
        return false;
    };
    payload(id, app)
        .and_then(|s| target(&s).ok())
        .is_some_and(|b| invoke(app, b, String::new()))
}
fn chat_scheme(app: &str) -> Option<&'static str> {
    let id = app.to_ascii_lowercase();
    if matches!(
        id.as_str(),
        "com.tinyspeck.slackmacgap" | "com.squirrel.slack.slack"
    ) || id.starts_with("com.tinyspeck.slack")
        || id.starts_with("91750d7e.slack_")
    {
        Some("slack")
    } else if id.starts_with("microsoft.yourphone_") {
        Some("ms-phone")
    } else if id.starts_with("5319275a.whatsapp") {
        Some("whatsapp")
    } else {
        None
    }
}
pub fn chat(app: &str) -> bool {
    chat_scheme(app).is_some()
}
fn link(app: &str, args: &str) -> bool {
    let Some((scheme, rest)) = args.split_once(':') else {
        return false;
    };
    !rest.is_empty()
        && !args.contains(['"', '\\'])
        && !args.chars().any(char::is_control)
        && ((scheme.eq_ignore_ascii_case("https") && rest.starts_with("//"))
            || chat_scheme(app).is_some_and(|v| v.eq_ignore_ascii_case(scheme)))
}
/// The toast's buttons, and whether it is a call, alarm or reminder.
pub(super) fn read(id: Id, app: &str) -> (Vec<Button>, bool) {
    let handler = std::cell::OnceCell::new();
    let xml = payload(id, app);
    let urgent = xml
        .as_deref()
        .is_some_and(|s| urgent_scenario(s).unwrap_or(false));
    let mut buttons = xml.and_then(|s| parse(&s).ok()).unwrap_or_default();
    buttons.retain(|b| {
        supported(app, b, || {
            *handler.get_or_init(|| registered(app).is_some())
        })
    });
    if chat(app) && !buttons.iter().any(|b| b.input.is_some()) {
        buttons.insert(
            0,
            Button {
                label: "Reply in app".into(),
                ..Default::default()
            },
        );
        // Preserve the existing overflow affordance for additional actions.
    }
    (buttons, urgent)
}
impl Button {
    pub fn opens_chat(&self) -> bool {
        self.args.is_empty() && self.label == "Reply in app"
    }
}
fn supported(app: &str, b: &Button, registered: impl FnOnce() -> bool) -> bool {
    match b.activation.as_str() {
        "protocol" => b.input.is_none() && link(app, &b.args),
        "" | "foreground" | "background" => registered(),
        _ => false,
    }
}
pub fn invoke(app: &str, b: Button, reply: String) -> bool {
    // The action runs on a worker. A game can take over after the click.
    if b.args.is_empty() || crate::desktop::game_holds_screen() {
        return false;
    }
    if b.activation == "protocol" && b.input.is_none() && link(app, &b.args) {
        use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        // SAFETY: only explicit HTTPS or sender-specific chat actions activated by the user.
        return unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(b.args),
                None,
                None,
                SW_SHOWNORMAL,
            )
            .0 as isize
                > 32
        };
    }
    if !matches!(b.activation.as_str(), "" | "foreground" | "background") {
        return false;
    }
    let Ok(_worker) = crate::status::Worker::new() else {
        return false;
    };
    let Some(class) = registered(app) else {
        return false;
    };
    let key = HSTRING::from(b.input.as_deref().unwrap_or_default());
    let value = HSTRING::from(reply);
    let data = [NOTIFICATION_USER_INPUT_DATA {
        Key: PCWSTR(key.as_ptr()),
        Value: PCWSTR(value.as_ptr()),
    }];
    // SAFETY: local COM server selected by the OS registration. Borrowed strings
    // and optional input remain alive until the synchronous call returns.
    unsafe {
        if let Ok(cb) = CoCreateInstance::<_, INotificationActivationCallback>(
            &class,
            None,
            CLSCTX_LOCAL_SERVER,
        ) {
            // Starting the COM server can take seconds. Recheck before dispatch.
            if crate::desktop::game_holds_screen() {
                return false;
            }
            if b.activation != "background" {
                let _ = windows::Win32::System::Com::CoAllowSetForegroundWindow(&cb, None);
            }
            return cb
                .Activate(
                    &HSTRING::from(app),
                    &HSTRING::from(b.args),
                    if b.input.is_some() { &data } else { &[] },
                )
                .is_ok();
        }
    }
    false
}
#[test]
fn synthetic_buttons() -> Result<()> {
    let _worker = crate::status::Worker::new()?;
    let buttons = parse(
        r#"<toast><actions><input id="message" type="text"/><action activationType="system" content="Dismiss" arguments="dismiss"/><action placement="contextMenu" content="Hidden" arguments="x"/><action content="Later" arguments="postpone"/><action hint-inputId="message" content="Send" arguments="reply"/></actions></toast>"#,
    )?;
    assert_eq!(buttons.len(), 2);
    assert!(!supported("", &buttons[0], || false));
    assert!(supported("", &buttons[0], || true));
    assert_eq!(buttons[0].input.as_deref(), Some("message"));
    assert!(parse("<toast/>")?.is_empty());
    Ok(())
}

#[test]
fn toast_xml_survives_worker_restarts() -> Result<()> {
    for _ in 0..3 {
        let _worker = crate::status::Worker::new()?;
        assert!(document("<toast/>")?.DocumentElement().is_ok());
        assert!(document("<!DOCTYPE toast><toast/>").is_err());
    }
    Ok(())
}

#[test]
fn notification_root_is_separate_from_reply() -> Result<()> {
    let _worker = crate::status::Worker::new()?;
    let xml = r#"<toast launch="slack://channel?id=1&amp;team=2" activationType="protocol"><actions><input type="text" id="other"/><input type="text" id="box"/><action hint-inputId="box" arguments="send" content="Send"/><action hint-inputId="missing" arguments="bad" content="Send"/></actions></toast>"#;
    assert!(same_sender(
        "Microsoft.YourPhone_8wekyb3d8bbwe!mirror",
        "Microsoft.YourPhone_8wekyb3d8bbwe!App"
    ));
    assert!(!same_sender("Other!mirror", "Other!App"));
    assert!(!same_sender(
        "Microsoft.YourPhone_8wekyb3d8bbwe!mirror",
        "Other!App"
    ));
    let root = target(xml)?;
    assert_eq!(root.args, "slack://channel?id=1&team=2");
    assert!(supported("com.tinyspeck.slackmacgap", &root, || false));
    assert!(!supported("unrelated", &root, || true));
    assert!(!link("com.tinyspeck.slackmacgap", "file:///x"));
    assert!(!link("5319275A.WhatsAppDesktop", r"C:\program.exe"));
    assert!(link(
        "Microsoft.YourPhone_8wekyb3d8bbwe!App",
        "ms-phone:example"
    ));
    let b = parse(xml)?;
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].input.as_deref(), Some("box"));
    Ok(())
}

#[test]
#[ignore = "count real chat routing support without invoking anything"]
fn installed_chat_actions() -> Result<()> {
    let _worker = crate::status::Worker::new()?;
    let items = super::live(&Default::default())?.ok_or(windows::Win32::Foundation::E_FAIL)?;
    for kind in ["slack", "whatsapp", "ms-phone"] {
        let mut counts = [0usize; 5];
        for item in items
            .iter()
            .filter(|n| chat_scheme(&n.app) == Some(kind))
            .take(32)
        {
            counts[0] += 1;
            if let Some(xml) = payload(item.id, &item.app) {
                counts[1] += 1;
                if let Ok(b) = target(&xml) {
                    counts[2] += usize::from(
                        !b.args.is_empty()
                            && supported(&item.app, &b, || registered(&item.app).is_some()),
                    );
                }
                let actions = read(item.id, &item.app).0;
                counts[3] += usize::from(actions.iter().any(|b| b.input.is_some()));
                counts[4] += usize::from(actions.iter().any(Button::opens_chat));
            }
        }
        println!("{kind} seen/matched/targets/inline/in-app {counts:?}");
    }
    Ok(())
}

#[test]
fn a_call_alarm_or_reminder_scenario_is_urgent() -> Result<()> {
    let _worker = crate::status::Worker::new()?;
    for name in ["incomingCall", "alarm", "reminder", "IncomingCall"] {
        assert!(urgent_scenario(&format!(r#"<toast scenario="{name}"/>"#))?);
    }
    assert!(!urgent_scenario("<toast/>")?);
    assert!(!urgent_scenario(r#"<toast scenario="urgent"/>"#)?);
    assert!(!urgent_scenario(r#"<toast launch="alarm"/>"#)?);
    Ok(())
}
