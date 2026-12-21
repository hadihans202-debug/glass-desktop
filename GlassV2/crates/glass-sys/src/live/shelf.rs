//! V1 NowBar shelf: a file dragged out of the shelf card into any app or folder (copy only).
use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::IDataObject,
            Ole::{DROPEFFECT_COPY, DROPEFFECT_NONE, OleInitialize, OleUninitialize},
        },
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop},
    },
    core::HSTRING,
};
/// Drag `file` out of `owner`'s window; true when it was dropped somewhere.
pub fn drag_out(owner: HWND, file: &std::path::Path) -> bool {
    if !file.is_absolute() {
        return false;
    }
    // SAFETY: OLE scoped to this call; the shell's own data object for the item; copy only.
    unsafe {
        if OleInitialize(None).is_err() {
            return false;
        }
        let dropped = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(file), None)
            .and_then(|item| item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
            .and_then(|data| SHDoDragDrop(Some(owner), &data, None, DROPEFFECT_COPY))
            .is_ok_and(|effect| effect != DROPEFFECT_NONE);
        OleUninitialize();
        dropped
    }
}
