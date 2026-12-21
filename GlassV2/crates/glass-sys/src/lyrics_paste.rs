//! A one-shot reader for the explicit Paste lyrics action. Never monitor the clipboard.
use windows::{
    Win32::{
        Foundation::HGLOBAL,
        System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT},
    },
    core::w,
};

pub fn read() -> Option<String> {
    // SAFETY: clipboard ownership is scoped to this call. No handles escape or are freed by us.
    unsafe {
        OpenClipboard(None).ok()?;
        let result = (|| {
            for flag in [
                w!("ExcludeClipboardContentFromMonitorProcessing"),
                w!("CanIncludeInClipboardHistory"),
                w!("Clipboard Viewer Ignore"),
                w!("KeePass Password Manager"),
            ] {
                let id = RegisterClipboardFormatW(flag);
                if id == 0 || IsClipboardFormatAvailable(id).is_ok() {
                    return None;
                }
            }
            let block = HGLOBAL(GetClipboardData(u32::from(CF_UNICODETEXT.0)).ok()?.0);
            let bytes = GlobalSize(block);
            if !(2..=2_097_154).contains(&bytes) {
                return None;
            }
            let p = GlobalLock(block).cast::<u16>();
            if p.is_null() {
                return None;
            }
            let text = decode(std::slice::from_raw_parts(p, bytes / 2));
            let _ = GlobalUnlock(block);
            text
        })();
        let _ = CloseClipboard();
        result
    }
}
fn decode(units: &[u16]) -> Option<String> {
    let end = units.iter().position(|&n| n == 0)?;
    String::from_utf16(&units[..end])
        .ok()
        .filter(|v| !v.trim().is_empty() && v.len() <= 1_048_576)
}
#[test]
fn bounded_terminated_text_only() {
    assert_eq!(decode(&[65, 0, 66]).as_deref(), Some("A"));
    assert!(decode(&[65]).is_none());
    assert!(decode(&[0xd800, 0]).is_none());
    assert!(decode(&[32, 0]).is_none());
}
