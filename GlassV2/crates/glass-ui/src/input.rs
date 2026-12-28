use crate::{Host, Node};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        UI::{
            Input::{GetCurrentInputMessageSource, IMO_HARDWARE, KeyboardAndMouse::*},
            WindowsAndMessaging::*,
        },
    },
    core::Result,
};
/// The mouse message this thread is handling came from a device: not `SendInput` (an AI that
/// drives the mouse), not a posted message.
fn hardware() -> bool {
    #[cfg(test)]
    if let Some(forced) = HARDWARE.get() {
        return forced;
    }
    let mut source = Default::default();
    // SAFETY: a live out-pointer; reads the current message's origin only.
    unsafe { GetCurrentInputMessageSource(&mut source) }.is_ok() && source.originId == IMO_HARDWARE
}
#[cfg(test)]
thread_local! { static HARDWARE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }
// Windows reserves the final wait slot for the message queue.
fn wait_handles<'a>(
    storage: &'a mut [HANDLE; 63],
    signals: &[HANDLE],
    removed: Option<HANDLE>,
) -> Result<&'a [HANDLE]> {
    let count = signals.len() + usize::from(removed.is_some());
    let out = storage
        .get_mut(..count)
        .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
    out[..signals.len()].copy_from_slice(signals);
    if let Some(event) = removed {
        out[signals.len()] = event;
    }
    Ok(out)
}

/// A held Space repeats as characters; where Space is its own key (Quick Look) it counts once.
fn repeated_space(wparam: usize, lparam: isize) -> bool {
    wparam == 32 && lparam & (1 << 30) != 0
}
#[test]
fn a_held_space_is_one_space() {
    assert!(!repeated_space(32, 1));
    assert!(repeated_space(32, 1 | 1 << 30));
    assert!(!repeated_space(usize::from(b'a'), 1 << 30));
}
#[test]
fn wait_slots_preserve_order_and_reserve_the_message_queue() -> Result<()> {
    let mut storage = [HANDLE::default(); 63];
    let signals = [HANDLE(std::ptr::without_provenance_mut(1)); 63];
    let removed = HANDLE(std::ptr::without_provenance_mut(2));
    assert!(wait_handles(&mut storage, &[], None)?.is_empty());
    assert_eq!(wait_handles(&mut storage, &signals, None)?, signals);
    let combined = wait_handles(&mut storage, &signals[..62], Some(removed))?;
    assert_eq!(&combined[..62], &signals[..62]);
    assert_eq!(combined[62], removed);
    assert!(wait_handles(&mut storage, &signals, Some(removed)).is_err());
    Ok(())
}

impl Node {
    /// Stable interactive containers surround animated child layers.
    pub fn hit(&self, x: i32, y: i32, targets: &[usize]) -> Option<usize> {
        fn walk(n: &Node, x: i32, y: i32, targets: &[usize], count: &mut usize) -> Option<usize> {
            let id = n.id(*count);
            *count += 1;
            let (x, y) = (x - n.x as i32, y - n.y as i32);
            let mut result = (x >= 0
                && y >= 0
                && x < n.width as i32
                && y < n.height as i32
                && targets.contains(&id))
            .then_some(id);
            for child in &n.children {
                result = walk(child, x, y, targets, count).or(result)
            }
            result
        }
        walk(self, x, y, targets, &mut 0)
    }
}
/// The target of a move over the bare plate (`Input::report_bare_moves`).
pub const PLATE: usize = usize::MAX;
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Event {
    Hover(Option<usize>),
    /// The pointer moved inside the hovered target (only after `report_moves`).
    /// Read `Input::position` to hover rows inside one region (a scrolling page).
    Move(usize),
    Focus(usize),
    Press(usize),
    Activate(usize),
    Context(usize),
    /// A middle click on a target.
    Middle(usize),
    Wheel(usize, i16),
    HorizontalWheel(usize, i16),
    Character(u16),
    Drag(usize, i32, i32),
    Release(usize),
    Cancel,
    Close,
}
/// The press a target gets (`Host::feedback`).
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Feedback {
    /// The engine presses it to this scale on the `Press` spring (and hover-tints a fill).
    Engine(f32),
    /// The surface animates it itself (its own `Transform` on the node or inside it).
    Own,
    /// A region (window drag, content pane, slider, backdrop) or no layer: no press.
    None,
}
/// Default feedback waiting for the surface's turn: applied on the next pump only if the
/// surface did not press (or, for hover, change any visual) while it handled the event.
#[derive(Clone, Copy)]
struct Due {
    id: usize,
    press: bool,
    key: bool,
    seen: [u32; 2],
}
#[derive(Default)]
pub struct Input {
    due: Option<Due>,
    // The press the engine holds (id, held by Enter/Space) and the fill it lit.
    held: Option<(usize, bool)>,
    lit: Option<usize>,
    keyed: bool,
    search: bool,
    composing: bool,
    command: Option<(u16, bool, bool)>,
    separate_space: bool,
    release_clicks: bool,
    // Seen visible since the last Close: a hidden host reports Close once, not every pump.
    shown: bool,
    viewport: Option<(u32, u32, crate::Scroll)>,
    pointer: [f32; 2],
    // The running wheel gesture: its target, where and when (`wheel_target`).
    wheel: Option<(usize, [f32; 2], u32)>,
    hover: Option<usize>,
    // What lay under the pointer when a press ended elsewhere than on its hovered item.
    left: Option<Option<usize>>,
    focus: Option<usize>,
    pressed: Option<(usize, i32, i32, bool)>,
    // TME_LEAVE is armed once per pointer entry, not on every move.
    tracking: bool,
    // A test's synthetic hover with the real cursor elsewhere: no leave re-arming.
    #[cfg(test)]
    fixture: bool,
    moves: bool,
    bare_moves: bool,
    // The fade's height (DIP, 0 off) and the one up now.
    soft: f32,
    fade: Option<crate::fade::Fade>,
    // The held button went down by hand; the `Activate` just returned came from a hand.
    down_hand: bool,
    by_hand: bool,
}
impl Input {
    pub fn scroller(&mut self) -> Option<&mut crate::Scroll> {
        self.viewport.as_mut().map(|(_, _, s)| s)
    }
    pub fn viewport(&mut self, host: &Host, top: u32, ids: Option<(usize, usize)>) -> Result<()> {
        let Some((frame, rows)) = ids else {
            self.fade = None;
            self.viewport = None;
            return Ok(());
        };
        let height = (host.layer(frame)?.Size()?.Y / host.scale()).round() as u32;
        if let Some((t, h, scroll)) = &mut self.viewport {
            // The band can move (a header grows, a sheet opens) without losing the scroll.
            *t = top;
            let limit = (host.layer(rows)?.Size()?.Y - host.layer(frame)?.Size()?.Y).max(0.);
            if *h != height || (scroll.limit() - limit).abs() > 0.1 {
                let old = scroll.position()?;
                scroll.resize(host, frame, rows)?;
                scroll.drag_to(old)?;
                *h = height;
            }
        } else {
            self.viewport = Some((top, height, crate::Scroll::attach(host, frame, rows)?));
        }
        if self.soft > 0. && !matches!(&self.fade, Some(f) if f.fits(host, frame, rows)) {
            // The old one goes first: dropping it restores the clip.
            self.fade = None;
            self.fade = Some(crate::fade::Fade::attach(host, frame, rows, self.soft)?);
        }
        Ok(())
    }
    /// Opt in: [`Self::viewport`] keeps a soft edge `len` DIP high on the list
    /// ([`crate::fade::Fade`]). Popups and other lists stay as they are.
    pub fn soft_edges(&mut self, len: f32) {
        self.soft = len;
        if len <= 0. {
            self.fade = None;
        }
    }
    /// True once, for the `Activate` just returned, when a real device pressed AND let go of
    /// the button: not `SendInput`, posted messages, the keyboard or accessibility.
    pub fn take_by_hand(&mut self) -> bool {
        std::mem::take(&mut self.by_hand)
    }
    /// Also send `Event::Move(PLATE)` for pointer moves over no target (fog that is wiped).
    pub fn report_bare_moves(&mut self, on: bool) {
        self.bare_moves = on;
    }

    /// Last pointer position in content DIP, including captured motion outside the host.
    /// File stacks use Space for Quick Look and Enter for opening a selection.
    /// Opt in to field navigation. 0 and 1 request IME preedit and commit.
    pub fn composing_search(&self) -> bool {
        self.composing
    }
    pub fn search_keys(&mut self) {
        self.search = true
    }
    pub fn command(&mut self) -> Option<(u16, bool, bool)> {
        self.command.take()
    }
    /// Follow an existing selection after an inline preview. This never takes
    /// system focus. Keyboard activation still checks the current target list.
    pub fn set_navigation_focus(&mut self, target: Option<usize>) {
        self.focus = target;
    }
    /// Opt in: a press that moved past the click slop and is let go on its own target is
    /// still a click (`Activate`, not `Release`). Not for a surface that drags on itself.
    pub fn click_on_release(&mut self) {
        self.release_clicks = true;
    }
    /// A mouse message another loop read (`type_in_with`): the same events and default
    /// feedback as a pump, with `on` as the surface's turn.
    pub fn pointer(
        &mut self,
        host: &mut Host,
        targets: &[usize],
        msg: &MSG,
        on: impl FnOnce(&mut Host, Event) -> Result<()>,
    ) -> Result<()> {
        if let Some(event) = self.handle(host, targets, msg)? {
            self.noted(host, event);
            on(host, event)?;
            self.settle(host);
        }
        Ok(())
    }
    /// Escape closes; a search field is also told it was Escape (command 27).
    fn escape(&mut self) -> Event {
        if self.search {
            self.command = Some((VK_ESCAPE.0, false, false));
        }
        Event::Close
    }
    pub fn separate_space(&mut self) {
        self.separate_space = true;
    }
    /// Also send `Event::Move` for pointer moves that stay on the same target.
    /// Windows coalesces mouse moves, so it is at most one per input frame.
    pub fn report_moves(&mut self, on: bool) {
        self.moves = on;
    }
    pub fn position(&self) -> [f32; 2] {
        self.pointer
    }

    /// A modal loop (a context menu, a drag) dispatches WM_MOUSELEAVE itself, so this input
    /// never reads it and would wait for one forever (the Dock stuck magnified after its
    /// menu). A leave tracker Windows no longer holds is armed again; with the pointer
    /// already outside, Windows posts the leave at once.
    fn rearm(&mut self, hwnd: HWND, captured: bool) -> Option<Event> {
        #[cfg(test)]
        if self.fixture {
            return None;
        }
        if !self.tracking || captured || self.pressed.is_some() {
            return None;
        }
        let size = size_of::<TRACKMOUSEEVENT>() as u32;
        let mut query = TRACKMOUSEEVENT {
            cbSize: size,
            dwFlags: TME_QUERY,
            ..Default::default()
        };
        let mut track = TRACKMOUSEEVENT {
            cbSize: size,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            ..Default::default()
        };
        // SAFETY: stack-owned structures; the tracked window belongs to this thread.
        let armed = unsafe {
            (TrackMouseEvent(&mut query).is_ok()
                && query.dwFlags.0 & TME_LEAVE.0 != 0
                && query.hwndTrack == hwnd)
                || TrackMouseEvent(&mut track).is_ok()
        };
        if armed {
            return None;
        }
        self.tracking = false;
        self.hover = None;
        Some(Event::Hover(None))
    }
    fn interrupted(&mut self, visible: bool, captured: bool) -> Option<Event> {
        if !visible {
            self.pressed = None;
            return std::mem::take(&mut self.shown).then_some(Event::Close);
        }
        self.shown = true;
        if !captured && self.pressed.take().is_some() {
            return Some(Event::Cancel);
        }
        None
    }

    pub fn wait(host: &Host, timeout: std::time::Duration) -> Result<()> {
        Self::wait_events(Some(host), &[], timeout)
    }
    pub fn wait_events(
        host: Option<&Host>,
        signals: &[HANDLE],
        timeout: std::time::Duration,
    ) -> Result<()> {
        Self::wait_timed(host, signals, timeout).map(drop)
    }
    /// [`Self::wait_events`] that says whether it woke because the time ran out: true means
    /// no signal or message was taken, so an inner wait may simply carry on. It can run out
    /// early (a host or a sampled plate with its own deadline).
    pub fn wait_timed(
        host: Option<&Host>,
        signals: &[HANDLE],
        timeout: std::time::Duration,
    ) -> Result<bool> {
        let mut storage = [HANDLE::default(); 63];
        let handles = wait_handles(&mut storage, signals, host.map(|h| h.ui.removed_event()))?;
        // Before the host: a sampled plate is re-checked even by a loop that has none
        // (Notification Center with no banner, a blocked-screen wait).
        let timeout = glass_sys::calm::settle(crate::liquid::sample::guard_wait(timeout));
        let timeout = host.map_or(timeout, |h| h.wait_limit(timeout));
        // SAFETY: the UI owns the removal event on this STA through the blocking wait.
        let woke = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(handles),
                timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if woke == WAIT_FAILED {
            return Err(windows::core::Error::from_thread());
        }
        Ok(woke == WAIT_TIMEOUT)
    }

    /// Dispatch the STA queue, including compositor work on the thread's message-only
    /// window. Route input by HWND so adjacent hosts retain independent capture state.
    pub fn pump(hosts: &mut [(&mut Input, &mut Host, &[usize])]) -> Result<Option<(usize, Event)>> {
        for (input, host, _) in hosts.iter_mut() {
            input.settle(host);
        }
        let event = Self::next(hosts)?;
        // A slider may have moved: retained plates retune on this wake.
        crate::liquid::follow();
        if let Some((i, e)) = event {
            let (input, host, _) = &mut hosts[i];
            input.noted(host, e);
        }
        Ok(event)
    }
    /// Apply the default feedback the surface left alone while it handled the last event.
    fn settle(&mut self, host: &mut Host) {
        host.follow_rows();
        let now = crate::motion::touched();
        if let Some(d) = self.due.take().filter(|_| host.visible()) {
            if d.press && now[0] == d.seen[0] {
                if let Feedback::Engine(depth) = host.feedback(d.id)
                    && host.press(d.id, true, depth, feel()).is_ok()
                {
                    self.held = Some((d.id, d.key));
                }
            } else if !d.press
                && now[1] == d.seen[1]
                && matches!(host.feedback(d.id), Feedback::Engine(_))
                && host.hover(d.id, true, feel()).is_ok_and(|tinted| tinted)
            {
                self.lit = Some(d.id);
            }
        }
        // A key press ends with its key, even when the key-up went to another window.
        // SAFETY: reads this thread's key state only.
        let up = || unsafe {
            GetKeyState(VK_RETURN.0 as i32) >= 0 && GetKeyState(VK_SPACE.0 as i32) >= 0
        };
        if matches!(self.held, Some((_, true))) && up() {
            self.release(host);
        }
    }
    fn release(&mut self, host: &mut Host) {
        if let Some((id, _)) = self.held.take() {
            let _ = host.press(id, false, 1., feel());
        }
    }
    /// Track what the default feedback must do after `event`: press on Press (and on
    /// Enter/Space), spring back on release, cancel, drag or close; hover-tint a fill.
    fn noted(&mut self, host: &mut Host, event: Event) {
        let seen = crate::motion::touched();
        let keyed = std::mem::take(&mut self.keyed);
        let due = |id, press, key| Due {
            id,
            press,
            key,
            seen,
        };
        match event {
            Event::Hover(now) if now != self.lit => {
                self.unlight(host);
                self.due = now.map(|id| due(id, false, false));
            }
            Event::Press(id) => self.due = Some(due(id, true, false)),
            Event::Activate(id) if keyed => {
                self.release(host);
                self.due = Some(due(id, true, true));
            }
            Event::Activate(_) | Event::Release(_) | Event::Cancel | Event::Drag(..) => {
                self.due = self.due.filter(|d| !d.press);
                self.release(host);
            }
            Event::Close => {
                self.due = None;
                self.release(host);
                self.unlight(host);
            }
            _ => {}
        }
    }
    fn unlight(&mut self, host: &Host) {
        if let Some(id) = self.lit.take() {
            let _ = host.hover(id, false, feel());
        }
    }
    fn next(hosts: &mut [(&mut Input, &mut Host, &[usize])]) -> Result<Option<(usize, Event)>> {
        for (input, ..) in hosts.iter_mut() {
            input.by_hand = false;
        }
        let mut msg = MSG::default();
        // SAFETY: dispatch only messages removed from this STA's queue.
        unsafe {
            for (i, (input, host, _)) in hosts.iter_mut().enumerate() {
                let captured = GetCapture() == host.hwnd();
                if host.take_close() {
                    input.pressed = None;
                    return Ok(Some((i, Event::Close)));
                }
                if let Some(event) = input
                    .interrupted(host.visible(), captured)
                    .or_else(|| input.rearm(host.hwnd(), captured))
                {
                    return Ok(Some((i, event)));
                }
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                for (i, (input, host, targets)) in hosts.iter_mut().enumerate() {
                    if msg.hwnd == host.hwnd()
                        && let Some(event) = input.handle(host, targets, &msg)?
                    {
                        return Ok(Some((i, event)));
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // A dispatched close or capture loss can empty the queue. Deliver it
        // before an idle wait, even when no more mouse messages are coming.
        for (i, (input, host, _)) in hosts.iter_mut().enumerate() {
            // SAFETY: query capture on the owning STA.
            let captured = unsafe { GetCapture() == host.hwnd() };
            if host.take_close() {
                input.pressed = None;
                return Ok(Some((i, Event::Close)));
            }
            if let Some(event) = input.interrupted(host.visible(), captured) {
                return Ok(Some((i, event)));
            }
            if let Some(now) = input.left.take().filter(|now| *now != input.hover) {
                input.hover = now;
                return Ok(Some((i, Event::Hover(now))));
            }
            host.sync_dpi()?
        }
        Ok(None)
    }
    pub fn poll(&mut self, host: &mut Host, targets: &[usize]) -> Result<Option<Event>> {
        Ok(Self::pump(&mut [(self, host, targets)])?.map(|(_, event)| event))
    }
    fn handle(&mut self, host: &mut Host, targets: &[usize], msg: &MSG) -> Result<Option<Event>> {
        let hwnd = host.hwnd();
        self.by_hand = false;
        // An Escape nobody took must not answer a later `Cancel`.
        if matches!(self.command, Some((27, ..))) {
            self.command = None;
        }
        // SAFETY: the pump matched this message to a live host on this STA.
        unsafe {
            let mut p = POINT {
                x: msg.lParam.0 as i16 as i32,
                y: (msg.lParam.0 >> 16) as i16 as i32,
            };
            if matches!(msg.message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL)
                && !ScreenToClient(hwnd, &mut p).as_bool()
            {
                return Ok(None);
            }
            if matches!(
                msg.message,
                WM_MOUSEMOVE
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_RBUTTONUP
                    | WM_MBUTTONUP
                    | WM_MOUSEWHEEL
                    | WM_MOUSEHWHEEL
            ) {
                self.pointer = [p.x, p.y].map(|value| (value - host.inset()) as f32 / host.scale());
            }
            let hit = || {
                if let Some((top, height, scroll)) = &self.viewport {
                    let [x, y] = self.pointer;
                    if y >= *top as f32 {
                        if y >= (*top + *height) as f32 {
                            return None;
                        }
                        let logical = y + scroll.position().ok()? / host.scale();
                        if logical < *top as f32 {
                            return None;
                        }
                        return host
                            .tree
                            .hit(x.floor() as i32, logical.floor() as i32, targets);
                    }
                }
                if let Some(id) = host.region_hit(p.x - host.inset(), p.y - host.inset()) {
                    return id.filter(|k| targets.contains(k));
                }
                host.tree.hit(
                    ((p.x - host.inset()) as f32 / host.scale()).floor() as i32,
                    ((p.y - host.inset()) as f32 / host.scale()).floor() as i32,
                    targets,
                )
            };
            if matches!(msg.message, WM_MOUSEMOVE | WM_LBUTTONDOWN) {
                self.left = None;
            }
            match msg.message {
                WM_MOUSEMOVE => {
                    if !self.tracking {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            ..Default::default()
                        };
                        TrackMouseEvent(&mut track)?;
                        self.tracking = true;
                    }
                    if let Some((id, start, y, drag)) = &mut self.pressed {
                        let dx = p.x - *start;
                        // A hand moves a little as it clicks: 6 DIP before it is a drag.
                        let slop = (6. * host.scale()).round() as i32;
                        if *drag || dx.abs() > slop || (p.y - *y).abs() > slop {
                            *drag = true;
                            return Ok(Some(Event::Drag(*id, dx, p.y - *y)));
                        }
                    } else {
                        let now = hit();
                        if self.hover != now {
                            self.hover = now;
                            return Ok(Some(Event::Hover(now)));
                        }
                        if let Some(id) = now.filter(|_| self.moves) {
                            return Ok(Some(Event::Move(id)));
                        }
                        if now.is_none() && self.bare_moves {
                            return Ok(Some(Event::Move(PLATE)));
                        }
                    }
                }
                // WM_MOUSELEAVE (one already answered by `rearm` is dropped)
                0x02A3 if self.tracking => {
                    self.tracking = false;
                    self.hover = None;
                    return Ok(Some(Event::Hover(None)));
                }
                WM_LBUTTONDOWN => {
                    // Before the hit test, so bare glass answers too; a light never blocks a click.
                    let _ = host.press_light(self.pointer);
                    if let Some(id) = hit() {
                        if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 == 0 {
                            let _ = SetFocus(Some(hwnd));
                        }
                        SetCapture(hwnd);
                        self.down_hand = hardware();
                        self.pressed = Some((id, p.x, p.y, false));
                        self.focus = Some(id);
                        return Ok(Some(Event::Press(id)));
                    }
                    if host.catches_empty() {
                        // Nothing is held or captured, so no `Activate` can follow.
                        return Ok(Some(Event::Press(usize::MAX)));
                    }
                }
                WM_LBUTTONUP => {
                    if let Some((id, _, _, drag)) = self.pressed.take() {
                        if GetCapture() == hwnd {
                            ReleaseCapture()?
                        }
                        let now = hit();
                        let on = now == Some(id);
                        self.by_hand =
                            on && (!drag || self.release_clicks) && self.down_hand && hardware();
                        if !on && now != self.hover {
                            // Windows says nothing more until the pointer moves again, and the
                            // owner may wait before it pumps: wake that wait.
                            self.left = Some(now);
                            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                        }
                        return Ok(Some(if drag && !(self.release_clicks && on) {
                            Event::Release(id)
                        } else if on {
                            Event::Activate(id)
                        } else {
                            Event::Cancel
                        }));
                    }
                }
                WM_RBUTTONUP => {
                    if let Some(id) = hit() {
                        return Ok(Some(Event::Context(id)));
                    }
                    if host.catches_empty() {
                        return Ok(Some(Event::Press(usize::MAX)));
                    }
                }
                WM_MBUTTONUP => {
                    if let Some(id) = hit() {
                        return Ok(Some(Event::Middle(id)));
                    }
                    if host.catches_empty() {
                        return Ok(Some(Event::Press(usize::MAX)));
                    }
                }
                WM_HOTKEY if self.search && msg.wParam.0 == 612 => {
                    self.command = Some((612, false, false));
                    return Ok(Some(Event::Close));
                }
                WM_IME_STARTCOMPOSITION if self.search => {
                    self.composing = true;
                    self.command = Some((0, false, false));
                    return Ok(Some(Event::Cancel));
                }
                WM_IME_ENDCOMPOSITION if self.search => {
                    self.composing = false;
                    self.command = Some((2, false, false));
                    return Ok(Some(Event::Cancel));
                }
                WM_IME_COMPOSITION if self.search => {
                    let commit = msg.lParam.0 & 0x800 != 0;
                    self.command = Some((u16::from(commit), msg.lParam.0 & 8 != 0, false));
                    return Ok(Some(Event::Cancel));
                }
                WM_CHAR if !(self.separate_space && repeated_space(msg.wParam.0, msg.lParam.0)) => {
                    return Ok(Some(Event::Character(msg.wParam.0 as u16)));
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    let over = hit().or_else(|| self.viewport.as_ref().map(|_| 0));
                    if let Some(id) = wheel_target(&mut self.wheel, over, self.pointer, msg.time) {
                        let d = (msg.wParam.0 >> 16) as i16;
                        return Ok(Some(if msg.message == WM_MOUSEWHEEL {
                            Event::Wheel(id, d)
                        } else {
                            Event::HorizontalWheel(id, d)
                        }));
                    }
                }
                WM_KEYDOWN if GetFocus() == hwnd => {
                    let key = VIRTUAL_KEY(msg.wParam.0 as u16);
                    if self.search && !self.composing {
                        if held_enter(key, msg.lParam) {
                            return Ok(None);
                        }
                        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                        if search_key(key, ctrl) {
                            self.command = Some((key.0, ctrl, GetKeyState(VK_SHIFT.0 as i32) < 0));
                            return Ok(Some(Event::Cancel));
                        }
                    }
                    if self.search && self.composing {
                        return Ok(None);
                    }
                    if key == VK_ESCAPE {
                        return Ok(Some(self.escape()));
                    }
                    if !targets.is_empty()
                        && matches!(key, VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT)
                    {
                        let back = matches!(key, VK_UP | VK_LEFT)
                            || (key == VK_TAB && GetKeyState(VK_SHIFT.0 as i32) < 0);
                        let n = targets.len();
                        let i = targets
                            .iter()
                            .position(|&x| Some(x) == self.focus)
                            .map(|i| if back { (i + n - 1) % n } else { (i + 1) % n })
                            .unwrap_or(if back { n - 1 } else { 0 });
                        self.focus = Some(targets[i]);
                        return Ok(Some(Event::Focus(targets[i])));
                    }
                    if self.pressed.is_none()
                        && matches!(key, VK_RETURN | VK_SPACE)
                        && msg.lParam.0 & (1 << 30) == 0
                        && let Some(id) = self.focus.filter(|id| targets.contains(id))
                    {
                        if self.separate_space && key == VK_SPACE {
                            return Ok(Some(Event::Character(32)));
                        }
                        self.keyed = true;
                        return Ok(Some(Event::Activate(id)));
                    }
                }
                WM_KEYUP
                    if matches!(VIRTUAL_KEY(msg.wParam.0 as u16), VK_RETURN | VK_SPACE)
                        && matches!(self.held, Some((_, true))) =>
                {
                    self.release(host)
                }
                _ => {}
            }
        }
        Ok(None)
    }
}
/// A wheel gesture belongs to the control it started on until the wheel rests, so
/// a slider scrolling under a still pointer is never turned by it.
fn wheel_target(
    held: &mut Option<(usize, [f32; 2], u32)>,
    hit: Option<usize>,
    at: [f32; 2],
    time: u32,
) -> Option<usize> {
    // 400 ms covers the gap between two notches of one scroll; 6 DIP is the click slop.
    let target = held
        .filter(|(_, from, last)| {
            time.wrapping_sub(*last) < 400
                && (at[0] - from[0]).abs() <= 6.
                && (at[1] - from[1]).abs() <= 6.
        })
        .map(|(id, ..)| id)
        .or(hit);
    *held = target.map(|id| (id, at, time));
    target
}
#[test]
fn a_scroll_keeps_its_first_target_until_it_rests() {
    let mut held = None;
    let at = [50., 50.];
    assert_eq!(wheel_target(&mut held, Some(0), at, 1000), Some(0));
    assert_eq!(wheel_target(&mut held, Some(7), at, 1100), Some(0));
    assert_eq!(wheel_target(&mut held, Some(7), at, 1400), Some(0));
    assert_eq!(
        wheel_target(&mut held, Some(7), at, 1900),
        Some(7),
        "rested"
    );
    assert_eq!(
        wheel_target(&mut held, Some(8), [50., 90.], 1950),
        Some(8),
        "moved"
    );
    assert_eq!(wheel_target(&mut None, None, at, 0), None);
}
/// A repeat of an Enter still held down: it would run what the first press opened.
fn held_enter(key: VIRTUAL_KEY, lparam: LPARAM) -> bool {
    key == VK_RETURN && lparam.0 & (1 << 30) != 0
}
#[test]
fn a_held_enter_does_not_repeat_in_a_search_field() {
    let (first, again) = (LPARAM(1), LPARAM(1 | 1 << 30));
    assert!(!held_enter(VK_RETURN, first));
    assert!(held_enter(VK_RETURN, again));
    assert!(!held_enter(VK_DOWN, again), "arrows repeat");
}
/// Keys a search field takes as a command (the rest arrive as characters).
fn search_key(key: VIRTUAL_KEY, ctrl: bool) -> bool {
    matches!(
        key,
        VK_TAB
            | VK_RETURN
            | VK_UP
            | VK_DOWN
            | VK_SPACE
            | VK_BACK
            | VK_LEFT
            | VK_RIGHT
            | VK_DELETE
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
    ) || (ctrl && matches!(key, VK_A | VK_C | VK_P | VK_V | VK_X))
}
thread_local! {
    static FEEL: std::cell::Cell<Option<(std::time::Instant, crate::Motion)>> =
        const { std::cell::Cell::new(None) };
}
/// `key`'s value in the settings text.
pub(crate) fn setting<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        l.trim_start_matches('\u{feff}')
            .strip_prefix(key)?
            .strip_prefix('=')
    })
}
/// A test proves the animated path, whatever this PC runs now.
#[cfg(test)]
pub(crate) fn hold_feel(motion: crate::Motion) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    FEEL.set(Some((end, motion)));
}
#[cfg(test)]
pub(crate) fn forget_feel() {
    FEEL.set(None);
}
/// The default press and hover motion: the `Press` spring, re-read at most every 2 s so
/// reduce motion, battery and games apply without a file read on every click.
pub(crate) fn feel() -> crate::Motion {
    use std::time::{Duration, Instant};
    if let Some((at, m)) = FEEL.get()
        && at.elapsed() < Duration::from_secs(2)
    {
        return m;
    }
    let text = glass_sys::settings_text();
    let m = crate::Motion::current(crate::Preset::Press, "buttons", |key| setting(&text, key));
    FEEL.set(Some((Instant::now(), m)));
    m
}
/// Hover tint of a resting fill: a clear hit area gets a faint neutral wash (seen on light
/// and dark glass), a tinted one a little more of its tint, an opaque one lightens.
pub(crate) fn lift(argb: u32) -> u32 {
    let a = argb >> 24;
    if a < 8 {
        0x1a80_8080
    } else if a < 0xf0 {
        ((a + 0x14).min(0xff) << 24) | (argb & 0xff_ffff)
    } else {
        let mix = |shift: u32| {
            let c = (argb >> shift) & 0xff;
            (c + (0xff - c) / 10) << shift
        };
        (argb & 0xff00_0000) | mix(16) | mix(8) | mix(0)
    }
}
#[test]
fn hover_lift() {
    assert_eq!(lift(0), 0x1a80_8080);
    assert_eq!(lift(0x2affffff), 0x3effffff);
    assert_eq!(lift(0xff000000), 0xff191919);
    assert_eq!(lift(0xffffffff), 0xffffffff);
}
#[test]
fn edges() -> Result<()> {
    use crate::*;
    let n = Node::group(
        Flow::Row,
        1,
        2,
        Align::Center,
        vec![
            Node::leaf(5, 5, Paint::Empty)?.keyed(1),
            Node::leaf(4, 4, Paint::Empty)?.keyed(2),
        ],
    )?;
    for (x, t) in [
        (-1, None),
        (0, None),
        (1, Some(1)),
        (5, Some(1)),
        (6, None),
        (7, None),
        (8, Some(2)),
        (12, None),
    ] {
        assert_eq!(n.hit(x, 2, &[1, 2]), t)
    }
    Ok(())
}

#[test]
fn lost_capture_interrupts_once() {
    let mut input = Input {
        pressed: Some((17, 200, 100, true)),
        ..Default::default()
    };
    assert_eq!(input.interrupted(true, true), None);
    assert_eq!(input.interrupted(true, false), Some(Event::Cancel));
    assert_eq!(input.interrupted(true, false), None);
    input.pressed = Some((3, 0, 0, false));
    assert_eq!(input.interrupted(false, true), Some(Event::Close));
    assert!(input.pressed.is_none());
}

/// Offscreen: a context menu's modal loop ate the WM_MOUSELEAVE (`tracking` still set, nothing
/// armed in Windows). The next pump arms leave tracking again and the hover ends.
#[test]
fn leave_lost_in_a_modal_loop_comes_back() -> Result<()> {
    use crate::{Kind, Paint};
    let ui = crate::Ui::new_proof()?;
    let tree = Node::leaf(40, 40, Paint::Empty)?.keyed(1);
    let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
    host.place([-32000, -32000], 0., 0)?;
    host.show_inactive()?;
    let mut input = Input {
        tracking: true,
        hover: Some(1),
        ..Default::default()
    };
    let mut seen = None;
    for _ in 0..50 {
        if let Some((_, e)) = Input::pump(&mut [(&mut input, &mut host, &[1])])? {
            seen = Some(e);
            break;
        }
        Input::wait(&host, std::time::Duration::from_millis(5))?;
    }
    assert_eq!(seen, Some(Event::Hover(None)));
    assert!(!input.tracking && input.hover.is_none());
    // The leave Windows posted for the re-armed tracker is not a second Hover(None).
    for _ in 0..5 {
        assert_eq!(Input::pump(&mut [(&mut input, &mut host, &[1])])?, None);
    }
    Ok(())
}
#[test]
fn hidden_host_closes_once() {
    let mut input = Input::default();
    assert_eq!(input.interrupted(false, false), None);
    assert_eq!(input.interrupted(true, false), None);
    assert_eq!(input.interrupted(false, false), Some(Event::Close));
    for _ in 0..3 {
        assert_eq!(input.interrupted(false, false), None);
    }
    assert_eq!(input.interrupted(true, false), None);
    assert_eq!(input.interrupted(false, false), Some(Event::Close));
}

#[test]
fn deferred_native_close_reaches_only_requested_host() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let root = Node::leaf(240, 120, crate::Paint::Empty)?;
    let mut host = ui.host(crate::Kind::Popup, &root, 200, false)?;
    host.animate_close();
    let mut input = Input::default();
    // SAFETY: synchronous message to this test's own hidden window.
    unsafe {
        SendMessageW(host.hwnd(), WM_CLOSE, None, None);
    }
    assert!(matches!(input.poll(&mut host, &[])?, Some(Event::Close)));
    assert!(!host.take_close());
    Ok(())
}
/// A press let go off its item, still inside the window (the wide menu bar): Windows sends no
/// more mouse messages, so the item's highlight ends with the next pump, not the next move.
#[test]
fn a_release_off_the_item_ends_its_hover() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(crate::Kind::Bar, &target_tree()?, 0, false)?;
    host.place([-32000, -32000], 0., 0)?;
    host.show_inactive()?;
    for (x, up) in [
        (200, Event::Cancel),
        (60, Event::Release(2)),
        (20, Event::Activate(2)),
    ] {
        let mut input = Input {
            hover: Some(2),
            tracking: true,
            fixture: true,
            ..Default::default()
        };
        // Its own capture is Windows' real one: the release is what ends the press here.
        let down = mouse(&host, WM_LBUTTONDOWN, 20, 20);
        input.handle(&mut host, &[2], &down)?;
        if matches!(up, Event::Release(_)) {
            let moved = mouse(&host, WM_MOUSEMOVE, x, 20);
            input.handle(&mut host, &[2], &moved)?;
        }
        let release = mouse(&host, WM_LBUTTONUP, x, 20);
        assert_eq!(input.handle(&mut host, &[2], &release)?, Some(up));
        let mut seen = Vec::new();
        for _ in 0..5 {
            seen.extend(Input::pump(&mut [(&mut input, &mut host, &[2])])?.map(|(_, e)| e));
        }
        let want = if x == 20 {
            vec![]
        } else {
            vec![Event::Hover(None)]
        };
        assert_eq!(seen, want, "let go at {x}");
    }
    // Off the window, as Windows posts it, with the real leave tracking running too.
    let mut input = Input {
        hover: Some(2),
        tracking: true,
        ..Default::default()
    };
    for (message, y) in [
        (WM_LBUTTONDOWN, 20),
        (WM_MOUSEMOVE, 400),
        (WM_LBUTTONUP, 400),
    ] {
        let m = mouse(&host, message, 20, y);
        // SAFETY: a plain mouse message to this test's own window.
        unsafe { PostMessageW(Some(host.hwnd()), message, m.wParam, m.lParam)? };
    }
    let mut seen = Vec::new();
    for _ in 0..12 {
        seen.extend(Input::pump(&mut [(&mut input, &mut host, &[2])])?.map(|(_, e)| e));
    }
    assert_eq!(seen.first(), Some(&Event::Press(2)));
    assert_eq!(seen.last(), Some(&Event::Hover(None)), "{seen:?}");
    Ok(())
}
/// A hidden bar host (never shown) with one 40-DIP target (key 2) at its top left.
#[cfg(test)]
fn target_tree() -> Result<Node> {
    use crate::Paint;
    Node::leaf(300, 80, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(0, 0, Node::leaf(40, 40, Paint::Empty)?.keyed(2))])
}
/// A mouse message at a DIP point of the host, handled as the pump would.
#[cfg(test)]
fn mouse(host: &Host, message: u32, x: i32, y: i32) -> MSG {
    let at = |v: i32| (v as f32 * host.scale()).round() as i32 + host.inset();
    MSG {
        hwnd: host.hwnd(),
        message,
        lParam: LPARAM(((at(y) << 16) | (at(x) & 0xffff)) as isize),
        ..Default::default()
    }
}

#[test]
fn a_click_that_moves_a_little_is_still_a_click() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    for percent in [100, 200] {
        let mut host = ui.host(crate::Kind::Bar, &target_tree()?, percent, false)?;
        let mut input = Input::default();
        let go = |input: &mut Input, host: &mut Host, m, x| {
            let msg = mouse(host, m, x, 20);
            input.handle(host, &[2], &msg)
        };
        go(&mut input, &mut host, WM_LBUTTONDOWN, 10)?;
        assert!(!matches!(
            go(&mut input, &mut host, WM_MOUSEMOVE, 15)?,
            Some(Event::Drag(..))
        ));
        assert_eq!(
            go(&mut input, &mut host, WM_LBUTTONUP, 15)?,
            Some(Event::Activate(2))
        );
        // Past the slop it is a drag, ending in a Release even on its own target.
        go(&mut input, &mut host, WM_LBUTTONDOWN, 10)?;
        assert!(matches!(
            go(&mut input, &mut host, WM_MOUSEMOVE, 17)?,
            Some(Event::Drag(2, ..))
        ));
        assert_eq!(
            go(&mut input, &mut host, WM_LBUTTONUP, 17)?,
            Some(Event::Release(2))
        );
        input.click_on_release();
        for (x, up) in [(30, Event::Activate(2)), (60, Event::Release(2))] {
            go(&mut input, &mut host, WM_LBUTTONDOWN, 10)?;
            go(&mut input, &mut host, WM_MOUSEMOVE, x)?;
            assert_eq!(go(&mut input, &mut host, WM_LBUTTONUP, x)?, Some(up));
        }
    }
    Ok(())
}

#[test]
fn an_empty_press_reaches_only_the_catching_host() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(crate::Kind::Bar, &target_tree()?, 100, false)?;
    let mut input = Input::default();
    let down = mouse(&host, WM_LBUTTONDOWN, 200, 40);
    assert_eq!(input.handle(&mut host, &[2], &down)?, None);
    host.catch_empty();
    assert_eq!(
        input.handle(&mut host, &[2], &down)?,
        Some(Event::Press(usize::MAX))
    );
    assert!(input.pressed.is_none(), "nothing is held");
    let up = mouse(&host, WM_LBUTTONUP, 200, 40);
    assert_eq!(input.handle(&mut host, &[2], &up)?, None, "no Activate");
    for other in [WM_RBUTTONUP, WM_MBUTTONUP] {
        let msg = mouse(&host, other, 200, 40);
        assert_eq!(
            input.handle(&mut host, &[2], &msg)?,
            Some(Event::Press(usize::MAX))
        );
    }
    assert_eq!(host.feedback(usize::MAX), Feedback::None);
    Ok(())
}

#[test]
fn a_middle_click_names_its_target() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(crate::Kind::Bar, &target_tree()?, 100, false)?;
    let mut input = Input::default();
    let on = mouse(&host, WM_MBUTTONUP, 20, 20);
    assert_eq!(input.handle(&mut host, &[2], &on)?, Some(Event::Middle(2)));
    assert_eq!(input.position(), [20., 20.]);
    let off = mouse(&host, WM_MBUTTONUP, 200, 40);
    assert_eq!(input.handle(&mut host, &[2], &off)?, None);
    Ok(())
}

#[test]
fn another_loop_can_hand_over_mouse_moves() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(crate::Kind::Bar, &target_tree()?, 100, false)?;
    let mut input = Input::default();
    let mut seen = None;
    let msg = mouse(&host, WM_MOUSEMOVE, 20, 20);
    input.pointer(&mut host, &[2], &msg, |_, e| {
        seen = Some(e);
        Ok(())
    })?;
    assert_eq!(seen, Some(Event::Hover(Some(2))));
    Ok(())
}

#[test]
fn a_search_field_marks_escape_until_the_next_message() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(crate::Kind::Bar, &target_tree()?, 100, false)?;
    let mut input = Input::default();
    assert_eq!(input.escape(), Event::Close);
    assert_eq!(input.command(), None);
    input.search_keys();
    assert_eq!(input.escape(), Event::Close);
    assert_eq!(input.command(), Some((27, false, false)));
    // Not taken: it must not answer a later Cancel.
    input.escape();
    let next = mouse(&host, WM_MOUSEMOVE, 200, 40);
    input.handle(&mut host, &[2], &next)?;
    assert_eq!(input.command(), None);
    Ok(())
}

#[test]
fn search_fields_get_copy_cut_and_pin() {
    for key in [VK_A, VK_V, VK_C, VK_X, VK_P] {
        assert!(search_key(key, true), "{key:?}");
        assert!(!search_key(key, false), "{key:?} types");
    }
    assert!(search_key(VK_RETURN, false));
}

#[test]
fn a_search_field_hands_on_the_page_keys() {
    for key in [VK_PRIOR, VK_NEXT] {
        assert!(search_key(key, false), "{key:?}");
    }
}

// Score against the monitor, even if most captured frames are late.
#[cfg(test)]
fn missed_tick(gap: f64, frame: f64) -> bool {
    gap >= 1.5 * frame
}

#[test]
fn capture_gap_never_rounds_away_a_lost_refresh() {
    for frame in [8.3695, 16.7391] {
        assert!(!missed_tick(frame + 0.001, frame));
        assert!(missed_tick(2. * frame - 0.001, frame));
        assert!(missed_tick(3. * frame, frame));
    }
}

/// Hidden proof of the engine's default feedback: classes, hover tint, press and spring
/// back on the `Press` spring (frames checked against DWM's refresh count), a cancelled
/// press, a surface's own press left alone, a region left still, and a key press.
#[test]
fn default_press_and_hover_frames() -> Result<()> {
    use crate::{
        Kind, Paint, Role,
        diagnostics::{
            Gesture, Observer, composition_counts, png, post_fixture, presentation_counts, timing,
        },
    };
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let rect = |w, h, argb| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb,
                radius: 6.,
                border: None,
            },
        )
    };
    let tree = Node::leaf(300, 80, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![
            (10, 10, rect(40, 40, u32::MAX)?.keyed(2)),
            (60, 10, rect(40, 40, 0)?.keyed(6)),
            (
                110,
                10,
                rect(120, 40, 0x30ffffff)?
                    .keyed(3)
                    .accessible("Row", Role::Button),
            ),
            (240, 10, rect(40, 40, 0x30ffffff)?.keyed(4)),
            (5, 55, Node::leaf(290, 20, Paint::Empty)?.keyed(5)),
        ])?;
    let targets = [2, 3, 4, 5, 6];
    let mut host = ui.host(Kind::Bar, &tree, 100, false)?;
    host.anchored(4, [0.5; 2])?;
    for (id, want) in [
        (1, Feedback::None),
        (2, Feedback::Engine(0.94)),
        (6, Feedback::Engine(0.94)),
        (3, Feedback::Engine(0.97)),
        (4, Feedback::Own),
        (5, Feedback::None),
    ] {
        assert_eq!(host.feedback(id), want, "target {id}");
    }
    // Input needs a shown window: show it far off every screen, without focus.
    // SAFETY: only this test's own window is moved and shown.
    unsafe {
        SetWindowPos(
            host.hwnd(),
            None,
            -32000,
            -32000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )?;
    }
    // The live machine may be in a game (instant motion): prove the animated path.
    let m = crate::Motion {
        preset: crate::Preset::Press,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    FEEL.set(Some((Instant::now() + Duration::from_secs(60), m)));
    let mut input = Input::default();
    // Observe the same isolated HWND for pixels and timing. CreateFromVisual
    // samples independently of display refresh, even on a 120 Hz monitor.
    let mut observer = Observer::new(&host)?;
    let dir = std::env::temp_dir();
    let inset = host.inset() as u32;
    let at = |x: u32| x + inset;
    // Captured (width of the white button at y 30, alpha at the clear button's centre).
    let watch = |observer: &mut Observer,
                 input: &mut Input,
                 host: &mut Host,
                 ms: u64,
                 proof: Option<&str>|
     -> Result<Vec<(usize, u8, usize)>> {
        let (mut out, start) = (vec![], Instant::now());
        let mut saved = Vec::new();
        let mut dims = (0, 0);
        while start.elapsed() < Duration::from_millis(ms) {
            while Input::pump(&mut [(input, host, &targets)])?.is_some() {}
            Input::wait(host, Duration::from_millis(2))?;
            observer.inspect_press(|w, h, px| {
                if proof.is_some() {
                    dims = (w, h);
                    saved.clear();
                    saved.extend_from_slice(px);
                }
                let row = &px[(30 * w * 4) as usize..(31 * w * 4) as usize];
                let a = |x: usize| row[x * 4 + 3];
                // Check both axes. Reusing the X spring for Y must still scale the height.
                let height = px
                    .chunks_exact(w as usize * 4)
                    .take(54)
                    .filter(|line| line[30 * 4 + 3] > 128)
                    .count();
                out.push(((0..56).filter(|&x| a(x) > 128).count(), a(80), height));
            })?;
        }
        // One PNG per requested proof, never a codec and file write per frame.
        if let Some(name) = proof {
            png(&dir.join(name), dims.0, dims.1, saved)?;
        }
        Ok(out)
    };
    let next = |input: &mut Input, host: &mut Host, g, x, y| -> Result<Option<Event>> {
        post_fixture(host, g, at(x), at(y))?;
        for _ in 0..50 {
            if let Some((_, e)) = Input::pump(&mut [(input, host, &targets)])? {
                return Ok(Some(e));
            }
            Input::wait(host, Duration::from_millis(2))?;
        }
        Ok(None)
    };
    // WGC sends a frame only when the window changes: the first ones show it at rest.
    let rest = watch(&mut observer, &mut input, &mut host, 300, None)?;
    let full = rest.last().map_or(0, |s| s.0);
    assert!((39..=41).contains(&full), "button width {rest:?}");
    // Hover: the clear button gets a faint wash, 100 ms in. (Leave tracking stays off:
    // the real cursor is elsewhere, so Windows would report a leave at once.)
    input.tracking = true;
    input.fixture = true;
    assert_eq!(
        next(&mut input, &mut host, Gesture::Hover, 80, 30)?,
        Some(Event::Hover(Some(6)))
    );
    let lit = watch(
        &mut observer,
        &mut input,
        &mut host,
        250,
        Some("glass-ui-hover.png"),
    )?;
    assert_eq!(input.lit, Some(6));
    assert!(
        lit.last().is_some_and(|s| s.1 > 10),
        "no hover tint {lit:?}"
    );
    // Press: down on the spring, held, then back to full on release.
    assert_eq!(
        next(&mut input, &mut host, Gesture::Press, 30, 30)?,
        Some(Event::Press(2))
    );
    let down = watch(
        &mut observer,
        &mut input,
        &mut host,
        250,
        Some("glass-ui-press-down.png"),
    )?;
    assert_eq!(input.held, Some((2, false)));
    let low = down.iter().map(|s| s.0).min().unwrap_or(0);
    assert!(
        down.last().is_some_and(|s| (36..=38).contains(&s.2)),
        "{down:?}"
    );
    assert!(
        (36..=38).contains(&low) && down.last().is_some_and(|s| s.0 <= 38),
        "{down:?}"
    );
    assert_eq!(
        next(&mut input, &mut host, Gesture::Release, 30, 30)?,
        Some(Event::Activate(2))
    );
    assert_eq!(input.held, None);
    let up = watch(&mut observer, &mut input, &mut host, 400, None)?;
    assert_eq!(up.last().map(|s| s.0), Some(full), "{up:?}");
    assert_eq!(up.last().map(|s| s.2), rest.last().map(|s| s.2), "{up:?}");
    // Timing: one more press and release, frame times only (no GPU readback while it runs).
    let (hz, _, _, _, period) = timing()?;
    let (m0, d0) = presentation_counts()?;
    let (r0, c0) = composition_counts()?;
    let mut gaps = Vec::with_capacity(128);
    // The PNG proof can leave old frames queued. None belong to the timed
    // gestures. Once measuring, drain before sleeping so a coarse Windows
    // message-wait tick cannot hold three frames across a gesture boundary.
    while observer.time()?.is_some() {}
    for (g, expected, ms) in [
        (Gesture::Press, Event::Press(2), 200),
        (Gesture::Release, Event::Activate(2), 260),
    ] {
        assert_eq!(next(&mut input, &mut host, g, 30, 30)?, Some(expected));
        let (mut last, start) = (None, Instant::now());
        loop {
            Input::pump(&mut [(&mut input, &mut host, &targets)])?;
            while let Some(t) = observer.time()? {
                gaps.extend(last.map(|l: i64| (t - l) as f64 / 1e4));
                last = Some(t);
            }
            if start.elapsed() >= Duration::from_millis(ms) {
                break;
            }
            crate::flush_frame()?;
        }
        assert!(last.is_some(), "gesture produced no frames");
    }
    let (m1, d1) = presentation_counts()?;
    let (r1, c1) = composition_counts()?;
    gaps.sort_by(f64::total_cmp);
    assert!(gaps.len() >= 10, "the press drew too few frames: {gaps:?}");
    let (frame, n) = (period / 1e4, gaps.len());
    let late = gaps.iter().filter(|&&g| missed_tick(g, frame)).count();
    eprintln!(
        "press proof at {hz:.0} Hz ({frame:.2} ms): {} frames, avg {:.2} ms, p99 {:.2}, worst {:.2}, late {late}; DWM missed {} dropped {} refreshes {} composed {}",
        gaps.len() + 2,
        gaps.iter().sum::<f64>() / n as f64,
        gaps[(n * 99 / 100).min(n - 1)],
        gaps.last().copied().unwrap_or_default(),
        m1 - m0,
        d1 - d0,
        r1.saturating_sub(r0),
        c1.saturating_sub(c0)
    );
    assert_eq!(late, 0, "late frames: {gaps:?}");
    // Cancelled: released off the button springs back without an Activate.
    next(&mut input, &mut host, Gesture::Press, 30, 30)?;
    watch(&mut observer, &mut input, &mut host, 60, None)?;
    assert_eq!(input.held, Some((2, false)));
    assert_eq!(
        next(&mut input, &mut host, Gesture::Release, 150, 70)?,
        Some(Event::Cancel)
    );
    assert_eq!(input.held, None);
    // The surface's own press on its event: the engine leaves it alone.
    assert_eq!(
        next(&mut input, &mut host, Gesture::Press, 150, 30)?,
        Some(Event::Press(3))
    );
    host.press(3, true, 0.9, m)?;
    watch(&mut observer, &mut input, &mut host, 30, None)?;
    assert_eq!(input.held, None);
    next(&mut input, &mut host, Gesture::Release, 150, 30)?;
    host.press(3, false, 1., m)?;
    // A region (a full-width strip) never presses.
    assert_eq!(
        next(&mut input, &mut host, Gesture::Press, 150, 65)?,
        Some(Event::Press(5))
    );
    watch(&mut observer, &mut input, &mut host, 30, None)?;
    assert_eq!(input.held, None);
    next(&mut input, &mut host, Gesture::Release, 150, 65)?;
    // Enter/Space: a keyboard Activate presses like a click; the key-up releases it.
    input.keyed = true;
    input.noted(&mut host, Event::Activate(2));
    assert!(input.due.is_some_and(|d| d.press && d.key && d.id == 2));
    input.noted(&mut host, Event::Activate(2));
    assert!(input.due.is_none(), "a mouse Activate presses nothing");
    input.held = Some((2, true));
    input.settle(&mut host);
    assert_eq!(input.held, None, "Enter is up: the press springs back");
    Ok(())
}

#[test]
fn a_timed_out_wait_is_told_from_a_signal() -> Result<()> {
    use std::time::Duration;
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{CreateEventW, SetEvent},
    };
    // SAFETY: this test's own unnamed event, closed below.
    let event = unsafe { CreateEventW(None, false, false, None)? };
    let mut msg = MSG::default();
    // SAFETY: drains this test thread's own queue.
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {}
    let quiet = Input::wait_timed(None, &[event], Duration::from_millis(10))?;
    // SAFETY: the event made above.
    unsafe { SetEvent(event)? };
    let signalled = Input::wait_timed(None, &[event], Duration::from_millis(10))?;
    // SAFETY: the event made above.
    unsafe { CloseHandle(event)? };
    assert!(quiet && !signalled, "{quiet} {signalled}");
    Ok(())
}

/// Only a press and a release that a device made count; `SendInput`, posted messages and the
/// keyboard do not.
#[test]
fn only_a_real_click_is_by_hand() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(crate::Kind::Bar, &target_tree()?, 0, false)?;
    host.place([-32000, -32000], 0., 0)?;
    host.show_inactive()?;
    let mut input = Input {
        fixture: true,
        ..Default::default()
    };
    let mut click = |input: &mut Input, down: bool, up: bool| -> Result<bool> {
        HARDWARE.set(Some(down));
        let m = mouse(&host, WM_LBUTTONDOWN, 20, 20);
        input.handle(&mut host, &[2], &m)?;
        HARDWARE.set(Some(up));
        let m = mouse(&host, WM_LBUTTONUP, 20, 20);
        assert_eq!(input.handle(&mut host, &[2], &m)?, Some(Event::Activate(2)));
        HARDWARE.set(None);
        Ok(input.take_by_hand())
    };
    assert!(click(&mut input, true, true)?);
    assert!(!input.take_by_hand(), "once");
    for (down, up) in [(false, false), (true, false), (false, true)] {
        assert!(!click(&mut input, down, up)?, "{down} {up}");
    }
    // A posted click has no device behind it.
    for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        let m = mouse(&host, message, 20, 20);
        // SAFETY: a plain mouse message to this test's own window.
        unsafe { PostMessageW(Some(host.hwnd()), message, m.wParam, m.lParam)? };
    }
    let mut seen = Vec::new();
    for _ in 0..8 {
        if let Some((_, e)) = Input::pump(&mut [(&mut input, &mut host, &[2])])? {
            seen.push((e, input.take_by_hand()));
        }
    }
    assert!(seen.contains(&(Event::Activate(2), false)), "{seen:?}");
    assert!(seen.iter().all(|(_, hand)| !hand), "{seen:?}");
    // A real click, then an `Activate` from the keyboard: the earlier hand is not carried on.
    input.by_hand = true;
    input.focus = Some(2);
    let enter = MSG {
        hwnd: host.hwnd(),
        message: WM_KEYUP,
        wParam: WPARAM(usize::from(VK_RETURN.0)),
        ..Default::default()
    };
    input.handle(&mut host, &[2], &enter)?;
    assert!(!input.take_by_hand());
    Ok(())
}
/// Moves over no target reach a surface only after it asked.
#[test]
fn bare_moves_are_opt_in() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(crate::Kind::Bar, &target_tree()?, 0, false)?;
    let mut input = Input {
        fixture: true,
        ..Default::default()
    };
    let bare = mouse(&host, WM_MOUSEMOVE, 200, 40);
    assert_eq!(input.handle(&mut host, &[2], &bare)?, None);
    input.report_bare_moves(true);
    assert_eq!(
        input.handle(&mut host, &[2], &bare)?,
        Some(Event::Move(PLATE))
    );
    assert_eq!(input.position(), [200., 40.]);
    let on = mouse(&host, WM_MOUSEMOVE, 20, 20);
    assert_eq!(
        input.handle(&mut host, &[2], &on)?,
        Some(Event::Hover(Some(2)))
    );
    Ok(())
}
