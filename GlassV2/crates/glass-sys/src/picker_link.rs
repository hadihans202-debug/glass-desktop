//! Numbers for ModePicker's hidden window: the lid light's progress (from the bar) and a game's
//! rate and lid look (from the Games window). Only numbers travel; the receiver checks each one.
//! ModePicker may run as admin: it lets these two messages through
//! (`ChangeWindowMessageFilterEx`).
use windows::{
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{FindWindowW, PostMessageW, RegisterWindowMessageW},
    },
    core::{HSTRING, w},
};

/// WPARAM: [`TIMER`], [`PAUSED`] or [`DOWNLOAD`], plus [`ENDED`] when that kind is over.
/// LPARAM: for a timer `pair(seconds left, total seconds)`; for a download its level, 0..=28.
pub const LID: &str = "GlassV2.ModePicker.Lid";
/// WPARAM: the plugged-in pair, LPARAM: the battery pair ([`game_pair`]); both 0: the game ended.
pub const GAME: &str = "GlassV2.ModePicker.Game";
pub const TIMER: usize = 1;
pub const PAUSED: usize = 2;
pub const DOWNLOAD: usize = 3;
pub const ENDED: usize = 0x10;

/// Two 32-bit numbers in one LPARAM (`low` in the low half).
pub fn pair(low: u32, high: u32) -> isize {
    (u64::from(low) | u64::from(high) << 32) as isize
}
pub fn unpair(value: isize) -> (u32, u32) {
    let v = value as u64;
    (v as u32, (v >> 32) as u32)
}
/// A game's refresh rate (0: leave) and lid choice (0: leave, 1: off, 2..: a pattern).
pub fn game_pair(hz: u16, lid: u16) -> u32 {
    u32::from(hz) | u32::from(lid) << 16
}
pub fn game_unpair(value: u32) -> (u16, u16) {
    (value as u16, (value >> 16) as u16)
}
/// The registered number of one of the two messages (0 when Windows would not).
pub fn message(name: &str) -> u32 {
    // SAFETY: registers a short constant name.
    unsafe { RegisterWindowMessageW(&HSTRING::from(name)) }
}
/// Posts to ModePicker without waiting; false when it does not run.
pub fn send(name: &str, wparam: usize, lparam: isize) -> bool {
    // Tests never talk to the running ModePicker.
    if cfg!(test) {
        return false;
    }
    let msg = message(name);
    // SAFETY: finds our hidden window by class and title and posts it two numbers.
    unsafe {
        msg != 0
            && FindWindowW(w!("GlassV2.ModePicker"), w!("ModePicker V2"))
                .is_ok_and(|h| PostMessageW(Some(h), msg, WPARAM(wparam), LPARAM(lparam)).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_survive_the_trip_and_tests_send_nothing() {
        assert_eq!(unpair(pair(61, 1500)), (61, 1500));
        assert_eq!(unpair(pair(u32::MAX, u32::MAX)), (u32::MAX, u32::MAX));
        assert_eq!(game_unpair(game_pair(120, 3)), (120, 3));
        assert_eq!(game_pair(0, 0), 0);
        let (lid, game) = (message(LID), message(GAME));
        assert!(lid >= 0xC000 && game >= 0xC000 && lid != game);
        assert!(!send(LID, TIMER, pair(1, 2)));
    }
}
