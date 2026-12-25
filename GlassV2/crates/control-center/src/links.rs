//! The Wi-Fi and Bluetooth rows: what each says about a click on it, and the place it keeps while
//! Windows' lists change under it. Pure state, no Windows calls; ids and names stay in memory.
use glass_sys::{
    controls::{Command, Failure},
    panel_data::Item,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// How long a row says how a click ended.
const DONE: Duration = Duration::from_secs(3);
const READ: Duration = Duration::from_secs(8);
/// A network or device missing from Windows' list keeps its row this long: one scan often misses
/// one that is still there, and a plain read knows no nearby devices.
const HOLD: Duration = Duration::from_secs(12);
/// A list that just opened rises in row by row; later rows come at once.
const OPENING: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Doing {
    Connect,
    Disconnect,
    Pair,
}
impl Doing {
    pub fn text(self) -> &'static str {
        match self {
            Self::Connect => "Connecting…",
            Self::Disconnect => "Disconnecting…",
            Self::Pair => "Pairing…",
        }
    }
    /// Longer than glass-sys can take itself (21 s, 14 s, 63 s with the connect that follows a
    /// pairing): only for a call that never returns.
    fn limit(self) -> Duration {
        Duration::from_secs(match self {
            Self::Connect => 22,
            Self::Disconnect => 15,
            Self::Pair => 65,
        })
    }
}
/// None while Windows works; then how it ended, with the reason in plain words.
pub type End = Option<Result<(), &'static str>>;
struct Link {
    wifi: bool,
    row: String,
    /// The id in the command (a profile, a network name, a device).
    sent: String,
    doing: Doing,
    end: End,
    /// Windows' own list has shown the end: from here the list is right, whatever it says.
    confirmed: bool,
    until: Instant,
}
#[derive(Default)]
struct List {
    /// The rows seen since the list opened: a row's number never goes to another one, so a click
    /// and an animation always mean the same device.
    slots: Vec<(String, Instant)>,
    opened: Option<Instant>,
    /// Missing from Windows' list since.
    gone: HashMap<String, Instant>,
}
#[derive(Default)]
pub struct Links {
    links: Vec<Link>,
    lists: [List; 2],
    /// A result left the row before any list confirmed it: the list has to be read again.
    unsure: bool,
}
fn key(wifi: bool, item: &Item) -> &str {
    if wifi { &item.name } else { &item.id }
}
/// What a row's command does, to which list, and the id it carries.
fn target(command: &Command) -> Option<(bool, Doing, &str)> {
    Some(match command {
        Command::ConnectWifi(id) | Command::JoinWifi(id, _) => (true, Doing::Connect, id),
        Command::DisconnectWifi => (true, Doing::Disconnect, ""),
        Command::ConnectDevice(id) => (false, Doing::Connect, id),
        Command::DisconnectDevice(id) => (false, Doing::Disconnect, id),
        Command::PairDevice(id) => (false, Doing::Pair, id),
        _ => return None,
    })
}
/// Why it didn't work, short enough for the row (268 DIP).
pub(crate) fn why(wifi: bool, doing: Doing, e: Failure) -> &'static str {
    use {Doing::*, Failure::*};
    match (wifi, doing, e) {
        (_, _, Busy) => "Not while a game is running",
        (_, _, Disabled) => "Stopped. Click to try again.",
        (true, Connect, Refused) => "Wrong password. Check it and try again.",
        (true, Connect, Unavailable) => "Can't join from here: use Wi-Fi Settings",
        (true, Connect, OutOfRange) => "Out of range. Move closer and try again.",
        (true, Connect, TimedOut) => "No answer. Move closer and try again.",
        (true, Connect, Failed) => "Didn't connect. Try again.",
        // Mice, keyboards and pads connect from their own side (V1).
        (false, Connect, Unavailable) => "Switch it on: it connects by itself",
        (false, Connect, _) => "Didn't connect. Is it on and in range?",
        (false, Disconnect, Unavailable) => "Switch it off to disconnect it",
        (_, Disconnect, _) => "Didn't disconnect. Try again.",
        (_, Pair, Unavailable) => "Pair it in Bluetooth Settings",
        (_, Pair, _) => "Didn't pair. Is it in pairing mode?",
    }
}
/// Windows' list shows what the click asked for.
fn reached(doing: Doing, item: &Item) -> bool {
    match doing {
        Doing::Connect => item.connected,
        Doing::Disconnect => !item.connected,
        Doing::Pair => item.paired,
    }
}
impl Link {
    fn finish(&mut self, end: Result<(), &'static str>, now: Instant) {
        self.until = now + if end.is_ok() { DONE } else { READ };
        self.end = Some(end);
    }
    /// The row shows the result at once; a list read just before it does not take it back.
    fn hold(&self, items: &mut [Item]) {
        if self.end != Some(Ok(())) || self.confirmed || self.doing == Doing::Pair {
            return;
        }
        let on = self.doing == Doing::Connect;
        for item in items {
            if key(self.wifi, item) == self.row {
                item.connected = on
            } else if self.wifi && on {
                item.connected = false
            }
        }
    }
}
impl Links {
    /// A row was clicked: it says so from this frame on, before anything is sent. A newer network
    /// click takes over from one still under way, as in Windows.
    pub fn begin(&mut self, command: &Command, row: &str, now: Instant) {
        let Some((wifi, doing, sent)) = target(command) else {
            return;
        };
        self.links
            .retain(|l| l.wifi != wifi || l.row != row && !(wifi && l.end.is_none()));
        self.links.push(Link {
            wifi,
            row: row.into(),
            sent: sent.into(),
            doing,
            end: None,
            confirmed: false,
            until: now + doing.limit(),
        });
    }
    /// What this row says about its last click.
    pub fn of(&self, wifi: bool, item: &Item) -> Option<(Doing, End)> {
        let l = (self.links.iter()).find(|l| l.wifi == wifi && l.row == key(wifi, item))?;
        Some((l.doing, l.end))
    }
    pub fn working(&self, wifi: bool, item: &Item) -> bool {
        matches!(self.of(wifi, item), Some((_, None)))
    }
    /// For the first page's tile and the bar's icon: the row at work, else the one that failed.
    pub fn any(&self, wifi: bool) -> Option<(Doing, End)> {
        let own = || self.links.iter().rev().filter(|l| l.wifi == wifi);
        let l = (own().find(|l| l.end.is_none()))
            .or_else(|| own().find(|l| l.end.is_some_and(|e| e.is_err())))?;
        Some((l.doing, l.end))
    }
    /// The bar's icon: a network or device on its way in. A joined network still is until Windows
    /// has it online, or the icon would warn in between.
    pub fn linking(&self, wifi: bool, online: bool) -> bool {
        self.links.iter().any(|l| {
            l.wifi == wifi
                && l.doing != Doing::Disconnect
                && (l.end.is_none() || wifi && !online && l.end == Some(Ok(())))
        })
    }
    /// True once when the rows' real state has to be read again.
    pub fn unsure(&mut self) -> bool {
        std::mem::take(&mut self.unsure)
    }
    /// A row whose click goes on elsewhere (the password page); None: every one still at work,
    /// as nothing was sent after all (a preview).
    pub fn forget(&mut self, wifi: bool, row: Option<&str>) {
        self.links
            .retain(|l| l.wifi != wifi || row.map_or(l.end.is_some(), |row| l.row != row));
    }
    /// Windows' answer to a row's command. An answer to a click that a newer one replaced, or
    /// that the list already gave, changes nothing. True when a row took it.
    // shortcut: one network clicked twice with another between: the first try's late failure ends
    // the second. Number the clicks if that is ever seen.
    pub fn settle(
        &mut self,
        command: &Command,
        result: Result<(), Failure>,
        items: &mut [Item],
        now: Instant,
    ) -> bool {
        let Some((wifi, asked, sent)) = target(command) else {
            return false;
        };
        let Some(l) =
            (self.links.iter_mut()).find(|l| l.wifi == wifi && l.sent == sent && l.end.is_none())
        else {
            return false;
        };
        let item = items.iter_mut().find(|i| key(wifi, i) == l.row);
        match result {
            Ok(()) => {
                l.doing = asked;
                if let (Doing::Pair, Some(item)) = (asked, item) {
                    item.paired = true;
                    if item.connected {
                        (l.doing, l.confirmed) = (Doing::Connect, true)
                    }
                }
                l.finish(Ok(()), now);
                l.hold(items);
            }
            Err(e) => l.finish(Err(why(wifi, l.doing, e)), now),
        }
        true
    }
    /// End what has said its piece, give up on what never came back and drop rows gone for good.
    /// Whether the rows changed.
    pub fn tick(&mut self, lists: [&mut Vec<Item>; 2], now: Instant) -> bool {
        let mut changed = false;
        for l in &mut self.links {
            if l.end.is_none() && now >= l.until {
                l.finish(Err(why(l.wifi, l.doing, Failure::TimedOut)), now);
                changed = true;
            }
        }
        let count = self.links.len();
        self.unsure |=
            (self.links.iter()).any(|l| now >= l.until && l.end == Some(Ok(())) && !l.confirmed);
        self.links.retain(|l| now < l.until);
        changed |= count != self.links.len();
        for ((list, items), wifi) in self.lists.iter_mut().zip(lists).zip([true, false]) {
            let count = items.len();
            let over = |since: &Instant| now.saturating_duration_since(*since) >= HOLD;
            items.retain(|i| !list.gone.get(key(wifi, i)).is_some_and(over));
            list.gone.retain(|_, since| !over(since));
            changed |= count != items.len();
        }
        changed
    }
    /// When to tick next.
    pub fn next(&self) -> Option<Instant> {
        let gone = (self.lists.iter()).flat_map(|l| l.gone.values().map(|at| *at + HOLD));
        self.links.iter().map(|l| l.until).chain(gone).min()
    }
    /// A list opens: the ones in use first, then the known, then the rest. After this no row
    /// changes place until it opens again.
    pub fn arrange(&mut self, wifi: bool, items: &mut [Item], now: Instant) {
        items.sort_by_key(|i| {
            let known = if wifi { !i.id.is_empty() } else { i.paired };
            let level = if wifi { i.level } else { None };
            (!i.connected, !known, std::cmp::Reverse(level))
        });
        let list = &mut self.lists[usize::from(!wifi)];
        list.slots = items.iter().map(|i| (key(wifi, i).into(), now)).collect();
        list.opened = Some(now);
    }
    /// Take Windows' new list into the one on show. `read`: the whole panel's read, which knows
    /// only paired devices, so a nearby one it lacks is not gone (the live list says when it is).
    pub fn merge(
        &mut self,
        wifi: bool,
        items: &mut Vec<Item>,
        fresh: Vec<Item>,
        read: bool,
        now: Instant,
    ) {
        let list = &mut self.lists[usize::from(!wifi)];
        let mut fresh: Vec<Option<Item>> = fresh.into_iter().map(Some).collect();
        for old in items.iter_mut() {
            let same = |n: &&mut Option<Item>| {
                (n.as_ref()).is_some_and(|n| key(wifi, n) == key(wifi, old))
            };
            let Some(mut new) = fresh.iter_mut().find(same).and_then(Option::take) else {
                if wifi || !read || old.paired || old.connected {
                    list.gone.entry(key(wifi, old).into()).or_insert(now);
                }
                // (A device keeps its state: the plain read can miss one. The network in use is
                // always in Windows' list.)
                old.connected &= !wifi;
                continue;
            };
            list.gone.remove(key(wifi, old));
            let stays = old.connected && new.connected;
            if wifi {
                // The link line follows its list a moment later: the row keeps its height.
                if stays && new.detail.is_empty() {
                    new.detail = std::mem::take(&mut old.detail)
                }
                // A few percent up and down is noise: the bars would blink.
                if let (Some(a), Some(b)) = (old.level, new.level)
                    && a.abs_diff(b) < 8
                {
                    new.level = old.level
                }
            } else {
                if stays {
                    new.level = new.level.or(old.level)
                }
                if new.icon == '\0' {
                    new.icon = old.icon
                }
            }
            *old = new;
        }
        items.extend(fresh.into_iter().flatten());
        for item in items.iter() {
            let row = key(wifi, item);
            if !list.slots.iter().any(|s| s.0 == row) {
                list.slots.push((row.into(), now))
            }
        }
        let gone = &list.gone;
        for l in self.links.iter_mut().filter(|l| l.wifi == wifi) {
            let here = |i: &&Item| key(wifi, i) == l.row && !gone.contains_key(&l.row);
            let Some(item) = items.iter().find(here) else {
                continue;
            };
            if !reached(l.doing, item) {
                // It was so and no longer is (a headset that came back by itself).
                if l.confirmed {
                    l.until = now
                }
                continue;
            }
            match l.end {
                // Paired: Windows connects it next, or glass-sys asks it to.
                None if l.doing == Doing::Pair && !item.connected => {
                    l.doing = Doing::Connect;
                    l.until = now + 2 * Doing::Connect.limit();
                }
                None => {
                    l.doing = match l.doing {
                        Doing::Pair => Doing::Connect,
                        doing => doing,
                    };
                    l.confirmed = true;
                    l.finish(Ok(()), now)
                }
                // It worked after all: the reason why not goes.
                Some(Err(_)) => l.until = now,
                Some(Ok(())) => l.confirmed = true,
            }
        }
        for l in self.links.iter().filter(|l| l.wifi == wifi) {
            l.hold(items)
        }
    }
    /// The radio is off: no rows, and none held.
    pub fn clear(&mut self, wifi: bool) {
        self.lists[usize::from(!wifi)].gone.clear()
    }
    /// The number that row `i` keeps while the list is open.
    pub fn slot(&self, wifi: bool, items: &[Item], i: usize) -> usize {
        let slots = &self.lists[usize::from(!wifi)].slots;
        let row = key(wifi, &items[i]);
        let known = slots.iter().position(|s| s.0 == row);
        known.unwrap_or(slots.len() + i)
    }
    /// The row with this number, if it is still there.
    pub fn row(&self, wifi: bool, items: &[Item], slot: usize) -> Option<usize> {
        (0..items.len()).find(|&i| self.slot(wifi, items, i) == slot)
    }
    /// How long this row waits for its turn to rise in (ms); None: it was there before.
    pub fn arrives(&self, wifi: bool, slot: usize, now: Instant) -> Option<f32> {
        let list = &self.lists[usize::from(!wifi)];
        let turn = slot.min(8) as f32 * 30.;
        match list.slots.get(slot) {
            Some((_, at)) if now.saturating_duration_since(*at) >= OPENING => None,
            Some((_, at)) if list.opened != Some(*at) => Some(0.),
            _ => Some(turn),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: &str, connected: bool, paired: bool) -> Item {
        Item {
            id: id.into(),
            name: id.into(),
            connected,
            paired,
            ..Default::default()
        }
    }
    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.name.as_str()).collect()
    }
    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn rows_keep_their_place_and_number_while_the_list_changes() {
        for wifi in [true, false] {
            let now = Instant::now();
            let mut l = Links::default();
            let mut items = vec![row("a", false, true), row("b", true, true)];
            l.arrange(wifi, &mut items, now);
            assert_eq!(names(&items), ["b", "a"], "sorted when it opens");
            // A new one comes first in Windows' list and another connects: nothing moves.
            let fresh = vec![
                row("new", false, false),
                row("a", true, true),
                row("b", false, true),
            ];
            l.merge(wifi, &mut items, fresh.clone(), false, now);
            assert_eq!(names(&items), ["b", "a", "new"]);
            assert!(items[1].connected && !items[0].connected);
            let slots = |l: &Links, items: &[Item]| -> Vec<usize> {
                (0..items.len()).map(|i| l.slot(wifi, items, i)).collect()
            };
            assert_eq!(slots(&l, &items), [0, 1, 2]);
            // One scan misses "b": it stays; missing for good it goes, the others keep theirs.
            l.merge(wifi, &mut items, fresh[..2].to_vec(), false, now + S(1));
            assert_eq!(names(&items), ["b", "a", "new"]);
            l.merge(wifi, &mut items, fresh.clone(), false, now + S(5));
            l.merge(wifi, &mut items, fresh[..2].to_vec(), false, now + S(9));
            assert!(!l.tick([&mut items, &mut vec![]], now + S(14)) || !wifi);
            let mut other = vec![];
            let lists = if wifi {
                [&mut items, &mut other]
            } else {
                [&mut other, &mut items]
            };
            assert!(l.tick(lists, now + S(21)));
            assert_eq!(names(&items), ["a", "new"]);
            assert_eq!(slots(&l, &items), [1, 2]);
            // A click sent just before the row went means nothing, never its neighbour.
            assert_eq!(l.row(wifi, &items, 0), None);
            assert_eq!(l.row(wifi, &items, 1), Some(0));
        }
    }
    #[test]
    fn a_plain_read_takes_nothing_from_the_live_list() {
        let now = Instant::now();
        let mut l = Links::default();
        let mut items = vec![row("buds", true, true), row("near", false, false)];
        items[0].level = Some(80);
        l.arrange(false, &mut items, now);
        l.merge(false, &mut items, vec![row("buds", true, true)], true, now);
        assert_eq!(names(&items), ["buds", "near"]);
        assert_eq!(items[0].level, Some(80));
        assert!(!l.tick([&mut vec![], &mut items], now + S(60)), "not gone");
        // Once the live list has missed it, a plain read does not bring it back.
        l.merge(false, &mut items, vec![row("buds", true, true)], false, now);
        l.merge(
            false,
            &mut items,
            vec![row("buds", true, true)],
            true,
            now + S(5),
        );
        assert!(l.tick([&mut vec![], &mut items], now + S(12)));
        assert_eq!(names(&items), ["buds"]);
        // Wi-Fi: noise in the signal and a list without its link line change nothing.
        let mut nets = vec![row("home", true, false)];
        (nets[0].level, nets[0].detail) = (Some(54), "5 GHz".into());
        l.arrange(true, &mut nets, now);
        let mut fresh = row("home", true, false);
        fresh.level = Some(58);
        l.merge(true, &mut nets, vec![fresh.clone()], false, now);
        assert_eq!((nets[0].level, &*nets[0].detail), (Some(54), "5 GHz"));
        fresh.level = Some(80);
        l.merge(true, &mut nets, vec![fresh], false, now);
        assert_eq!(nets[0].level, Some(80));
    }
    #[test]
    fn a_click_works_ends_and_times_out_on_its_row() {
        let now = Instant::now();
        let connect = Command::ConnectDevice("buds".into());
        let mut l = Links::default();
        let mut items = vec![row("buds", false, true)];
        l.arrange(false, &mut items, now);
        l.begin(&connect, "buds", now);
        assert_eq!(l.of(false, &items[0]), Some((Doing::Connect, None)));
        // A list that still says "not connected" does not end it.
        l.merge(
            false,
            &mut items,
            vec![row("buds", false, true)],
            false,
            now,
        );
        assert!(l.working(false, &items[0]));
        // The answer ends it at once, and a list read before it does not take it back.
        l.settle(&connect, Ok(()), &mut items, now + S(2));
        assert_eq!(l.of(false, &items[0]), Some((Doing::Connect, Some(Ok(())))));
        assert!(items[0].connected);
        l.merge(
            false,
            &mut items,
            vec![row("buds", false, true)],
            false,
            now + S(2),
        );
        assert!(items[0].connected);
        let changed = l.tick([&mut vec![], &mut items], now + S(5));
        let next = l.next();
        assert!(changed && next.is_none() && l.of(false, &items[0]).is_none());
        // The other way round: Windows' own event comes before the call returns.
        let leave = Command::DisconnectDevice("buds".into());
        l.begin(&leave, "buds", now);
        l.merge(
            false,
            &mut items,
            vec![row("buds", false, true)],
            false,
            now,
        );
        assert_eq!(
            l.of(false, &items[0]),
            Some((Doing::Disconnect, Some(Ok(()))))
        );
        l.settle(&leave, Err(Failure::TimedOut), &mut items, now);
        assert_eq!(
            l.of(false, &items[0]),
            Some((Doing::Disconnect, Some(Ok(()))))
        );
        // Refused: the reason stays to be read, then the row is as before.
        l.begin(&connect, "buds", now);
        l.settle(&connect, Err(Failure::TimedOut), &mut items, now);
        let end = Some(Err("Didn't connect. Is it on and in range?"));
        assert_eq!(l.of(false, &items[0]), Some((Doing::Connect, end)));
        assert!(!l.tick([&mut vec![], &mut items], now + S(7)));
        assert!(l.tick([&mut vec![], &mut items], now + S(8)));
        // Never answered: it gives up by itself, and the late answer changes nothing.
        l.begin(&connect, "buds", now);
        let changed = l.tick([&mut vec![], &mut items], now + S(21));
        let next = l.next();
        assert!(!changed && next == Some(now + S(22)));
        assert!(l.tick([&mut vec![], &mut items], now + S(22)));
        assert_eq!(l.of(false, &items[0]), Some((Doing::Connect, end)));
        assert!(!l.working(false, &items[0]), "it can be clicked again");
        l.settle(&connect, Err(Failure::Failed), &mut items, now + S(23));
        assert_eq!(l.of(false, &items[0]), Some((Doing::Connect, end)));
    }
    #[test]
    fn once_windows_agrees_its_next_word_counts() {
        let now = Instant::now();
        for (wifi, on) in [(true, true), (false, true), (false, false)] {
            let command = match (wifi, on) {
                (true, _) => Command::ConnectWifi("x".into()),
                (_, true) => Command::ConnectDevice("x".into()),
                _ => Command::DisconnectDevice("x".into()),
            };
            let mut l = Links::default();
            let mut items = vec![row("x", !on, true)];
            let mut other = vec![];
            l.begin(&command, "x", now);
            assert!(l.settle(&command, Ok(()), &mut items, now));
            // A list read before the answer, Windows' agreement, then the opposite 2 s later.
            for (at, says, shown) in [(0, !on, on), (1, on, on), (2, !on, !on)] {
                let fresh = vec![row("x", says, true)];
                l.merge(wifi, &mut items, fresh, false, now + S(at));
                assert_eq!(items[0].connected, shown, "{wifi} {on} {at}");
            }
            // The row stops saying how the click ended: that is over.
            let lists = if wifi {
                [&mut items, &mut other]
            } else {
                [&mut other, &mut items]
            };
            assert!(l.tick(lists, now + S(2)) && l.of(wifi, &items[0]).is_none());
            assert!(!l.unsure());
        }
        // No list ever agreed: the real state is asked for when the row stops saying it.
        let command = Command::DisconnectDevice("x".into());
        let (mut l, mut items) = (Links::default(), vec![row("x", true, true)]);
        l.begin(&command, "x", now);
        l.settle(&command, Ok(()), &mut items, now);
        assert!(!l.unsure() && l.tick([&mut vec![], &mut items], now + DONE));
        assert!(l.unsure() && !l.unsure());
    }
    #[test]
    fn the_bar_icon_follows_what_comes_in_only() {
        let now = Instant::now();
        let (mut l, mut items) = (Links::default(), vec![row("home", false, false)]);
        let connect = Command::ConnectWifi("home".into());
        l.begin(&connect, "home", now);
        assert!(l.linking(true, true) && !l.linking(false, false));
        // Joined, but not online yet: still on its way, at most as long as the row says so.
        l.settle(&connect, Ok(()), &mut items, now);
        assert!(l.linking(true, false) && !l.linking(true, true));
        l.tick([&mut items, &mut vec![]], now + DONE);
        assert!(!l.linking(true, false));
        l.begin(&Command::DisconnectWifi, "home", now);
        l.begin(&Command::DisconnectDevice("x".into()), "x", now);
        assert!(!l.linking(true, false) && !l.linking(false, true));
    }
    #[test]
    fn a_paired_device_goes_on_to_connect() {
        let now = Instant::now();
        let pair = Command::PairDevice("buds".into());
        let mut l = Links::default();
        let mut items = vec![row("buds", false, false)];
        l.begin(&pair, "buds", now);
        assert_eq!(l.any(false), Some((Doing::Pair, None)));
        l.merge(
            false,
            &mut items,
            vec![row("buds", false, true)],
            false,
            now,
        );
        assert_eq!(l.any(false), Some((Doing::Connect, None)));
        l.settle(&pair, Ok(()), &mut items, now);
        // It never connected (a phone): it is paired, and nothing claims more.
        assert_eq!(l.of(false, &items[0]), Some((Doing::Pair, Some(Ok(())))));
        assert!(items[0].paired && !items[0].connected);
    }
    #[test]
    fn a_newer_network_takes_over() {
        let now = Instant::now();
        let mut l = Links::default();
        let mut items = vec![row("a", true, false), row("b", false, false)];
        let (a, b) = (
            Command::ConnectWifi("a".into()),
            Command::ConnectWifi("b".into()),
        );
        items[0].connected = false;
        l.begin(&a, "a", now);
        l.begin(&b, "b", now);
        assert!(!l.working(true, &items[0]) && l.working(true, &items[1]));
        l.settle(&a, Err(Failure::Failed), &mut items, now);
        assert!(l.of(true, &items[0]).is_none(), "not a failure of its own");
        items[0].connected = true;
        l.settle(&b, Ok(()), &mut items, now);
        assert!(items[1].connected && !items[0].connected);
        // Two devices are two clicks.
        l.begin(&Command::ConnectDevice("x".into()), "x", now);
        l.begin(&Command::ConnectDevice("y".into()), "y", now);
        assert_eq!(l.links.iter().filter(|l| !l.wifi).count(), 2);
    }
}
