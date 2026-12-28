use crate::Host;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Variant::VARIANT,
        UI::{
            Accessibility::*, Controls::*, Input::KeyboardAndMouse::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{IUnknown, Result, implement, w},
};

/// Native single-line control. No polling or logging of the entered text.
pub struct TextBox<'a, 'ui> {
    hwnd: HWND,
    backing: HWND,
    host: &'a mut Host<'ui>,
    font: HFONT,
    edit_provider: IRawElementProviderSimple,
}
impl<'a, 'ui> TextBox<'a, 'ui> {
    pub fn new(host: &'a mut Host<'ui>, name: &str, rect: [i32; 4]) -> Result<Self> {
        Self::create(host, name, rect, ES_AUTOHSCROLL as u32, 512)
    }
    /// A box of many lines: words wrap, Enter starts a line, the wheel scrolls, up to
    /// `limit` characters. Keep both [`Self::hwnd`] and [`Self::backing`] out of screen
    /// reads where the text is private.
    pub fn many_lines(
        host: &'a mut Host<'ui>,
        name: &str,
        rect: [i32; 4],
        limit: u32,
    ) -> Result<Self> {
        let style = (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32;
        let edit = Self::create(host, name, rect, style, limit)?;
        // SAFETY: our own new control, on its own thread.
        unsafe { SetWindowSubclass(edit.hwnd, Some(wheel), 3, 0).ok()? };
        Ok(edit)
    }
    /// The window under the edit control.
    pub fn backing(&self) -> HWND {
        self.backing
    }
    fn create(
        host: &'a mut Host<'ui>,
        name: &str,
        rect: [i32; 4],
        style: u32,
        limit: u32,
    ) -> Result<Self> {
        let [x, y, width, height] = rect.map(|v| (v as f32 * host.scale()).round() as i32);
        // SAFETY: this STA owns the parent and child. Strings live through synchronous calls.
        unsafe {
            let mut point = POINT {
                x: x + host.inset(),
                y: y + host.inset(),
            };
            ClientToScreen(host.hwnd(), &mut point).ok()?;
            // Separate native backing prevents a composition target from covering the caret.
            let backing = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_CLIPCHILDREN,
                point.x,
                point.y,
                width,
                height,
                Some(host.hwnd()),
                None,
                None,
                None,
            )?;
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!(""),
                WS_VISIBLE | WS_CHILD | WS_TABSTOP | WINDOW_STYLE(style),
                0,
                0,
                width,
                height,
                Some(backing),
                None,
                None,
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    let _ = DestroyWindow(backing);
                    return Err(error);
                }
            };
            let font = Self::font(host.scale());

            let edit = Self {
                backing,
                hwnd,
                host,
                font,
                edit_provider: Provider {
                    hwnd,
                    name: name.to_owned().into(),
                    role: UIA_EditControlTypeId.into(),
                }
                .into(),
            };
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            SendMessageW(hwnd, EM_SETLIMITTEXT, Some(WPARAM(limit as usize)), None);
            SetWindowSubclass(backing, Some(colors), 2, 0).ok()?;
            SetWindowSubclass(
                hwnd,
                Some(provider_proc),
                1,
                windows::core::Interface::as_raw(&edit.edit_provider) as usize,
            )
            .ok()?;

            Ok(edit)
        }
    }
    fn font(scale: f32) -> HFONT {
        // SAFETY: fixed font name, caller owns the returned handle.
        unsafe {
            CreateFontW(
                -(16. * scale) as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI Variable Text"),
            )
        }
    }
    pub fn host(&self) -> &Host<'ui> {
        self.host
    }
    pub(crate) fn host_mut(&mut self) -> &mut Host<'ui> {
        self.host
    }
    /// Only after a user click or Tab. The owner and native backing are separate top-level windows.
    pub fn focus(&self, editor: bool) -> Result<()> {
        let (top, child) = if editor {
            (self.backing, self.hwnd)
        } else {
            (self.host.hwnd(), self.host.hwnd())
        };
        // SAFETY: same STA and user-initiated routing between these two owned windows.
        unsafe {
            if GetActiveWindow() != top {
                let _ = SetActiveWindow(top);
            }
            let _ = SetFocus(Some(child));
        }
        Ok(())
    }
    pub fn show(&self) {
        // Backstop only: a host that never showed (a refused open) gets no topmost field over
        // it. A parked, cloaked host still counts as visible, so callers check the refusal.
        if !self.host.visible() {
            return;
        }
        // SAFETY: only show our own owned backing window, never activate on show.
        unsafe {
            let _ = ShowWindow(self.backing, SW_SHOWNOACTIVATE);
        }
    }
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
    pub fn selected(&self) -> bool {
        // SAFETY: selection indices fit in 16 bits under the control's input limit.
        let pair = unsafe { SendMessageW(self.hwnd, EM_GETSEL, None, None) }.0 as u32;
        pair >> 16 != pair & 65535
    }
    pub fn text(&self) -> Vec<u16> {
        // SAFETY: a length query on our own control.
        let len = unsafe { GetWindowTextLengthW(self.hwnd) };
        let mut text = vec![0; len.max(0) as usize + 1];
        // SAFETY: buffer length includes the terminating NUL.
        let n = unsafe { GetWindowTextW(self.hwnd, &mut text) };
        text.truncate(n as usize);
        text
    }
    /// Returns true if the key was consumed before TranslateMessage.
    pub fn key(&self, key: VIRTUAL_KEY, ctrl: bool) -> bool {
        match key {
            VK_A if ctrl => self.select_all(),
            VK_DELETE | VK_BACK if !ctrl => {
                self.prepare_delete(key == VK_BACK);
                return false;
            }
            _ => return false,
        }
        true
    }
    pub fn select_all(&self) {
        // SAFETY: EM_SETSEL accepts -1 to extend to the end.
        unsafe {
            SendMessageW(self.hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
    /// Select any surrogate pair straddling a deletion before native editing.
    pub fn prepare_delete(&self, back: bool) {
        // SAFETY: synchronous calls on this control only.
        unsafe {
            let pair = SendMessageW(self.hwnd, EM_GETSEL, None, None).0 as u32;
            let (a, b) = delete_range(
                &self.text(),
                (pair & 65535) as usize,
                (pair >> 16) as usize,
                back,
            );
            if a != b {
                SendMessageW(
                    self.hwnd,
                    EM_SETSEL,
                    Some(WPARAM(a)),
                    Some(LPARAM(b as isize)),
                );
            }
        }
    }
}
fn delete_range(text: &[u16], mut a: usize, mut b: usize, back: bool) -> (usize, usize) {
    if a == b {
        if back {
            a = a.saturating_sub(1)
        } else {
            b = (b + 1).min(text.len())
        }
    }
    // A surrogate pair, or a line break (CR LF), goes as one.
    let split = |i: usize| {
        i > 0
            && i < text.len()
            && ((0xd800..=0xdbff).contains(&text[i - 1]) && (0xdc00..=0xdfff).contains(&text[i])
                || text[i - 1] == 13 && text[i] == 10)
    };
    if split(a) {
        a -= 1
    }
    if split(b) {
        b += 1
    }
    (a, b)
}
impl Drop for TextBox<'_, '_> {
    fn drop(&mut self) {
        // SAFETY: remove our annotations before destroying the edit and freeing its font.
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(provider_proc), 1);
            let _ = RemoveWindowSubclass(self.hwnd, Some(wheel), 3);
            let _ = RemoveWindowSubclass(self.backing, Some(colors), 2);
            let _ = UiaDisconnectProvider(&self.edit_provider);

            let _ = DestroyWindow(self.backing);
            let _ = DeleteObject(self.font.into());
        }
    }
}
#[test]
fn paired_deletion() {
    let text: Vec<_> = "a\u{1f604}b".encode_utf16().collect();
    for (a, b, back) in [
        (3, 3, true),
        (1, 1, false),
        (2, 2, true),
        (2, 2, false),
        (1, 2, false),
    ] {
        assert_eq!(delete_range(&text, a, b, back), (1, 3))
    }
    assert_eq!(delete_range(&text, 0, 0, true), (0, 0));
    assert_eq!(delete_range(&text, 4, 4, false), (4, 4));
    let lines: Vec<_> = "a\r\nb".encode_utf16().collect();
    for (at, back) in [(3, true), (1, false), (2, true), (2, false)] {
        assert_eq!(delete_range(&lines, at, at, back), (1, 3))
    }
}
#[test]
fn many_lines_box() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let tree = crate::Node::leaf(300, 200, crate::Paint::Empty)?;
    let mut host = ui.host(crate::Kind::Bar, &tree, 100, false)?;
    let edit = TextBox::many_lines(&mut host, "Script", [10, 10, 200, 100], 20_000)?;
    // SAFETY: messages and a style read on the test's own hidden controls.
    unsafe {
        let style = GetWindowLongW(edit.hwnd(), GWL_STYLE) as u32;
        assert!(style & ES_MULTILINE as u32 != 0 && style & ES_AUTOHSCROLL as u32 == 0);
        assert_eq!(
            SendMessageW(edit.hwnd(), EM_GETLIMITTEXT, None, None).0,
            20_000
        );
        let text = windows::core::HSTRING::from("line\r\n".repeat(60));
        SetWindowTextW(edit.hwnd(), &text)?;
        let first = || SendMessageW(edit.hwnd(), EM_GETFIRSTVISIBLELINE, None, None).0;
        assert_eq!(first(), 0);
        // One notch towards the reader.
        let down = WPARAM(((-(WHEEL_DELTA as i32)) << 16) as u32 as usize);
        SendMessageW(edit.hwnd(), WM_MOUSEWHEEL, Some(down), None);
        assert_eq!(first(), 3, "the wheel scrolls");
        // A slow touchpad swipe: steps of a sixth of a notch, half a line each.
        let step = WPARAM(((-20i32) << 16) as u32 as usize);
        for _ in 0..4 {
            SendMessageW(edit.hwnd(), WM_MOUSEWHEEL, Some(step), None);
        }
        assert_eq!(first(), 5, "small steps add up");
        assert!(!IsWindowVisible(edit.backing()).as_bool());
    }
    Ok(())
}
unsafe extern "system" fn wheel(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: line scrolling of our own edit control.
    unsafe {
        if msg == WM_MOUSEWHEEL {
            // Three lines a notch. A touchpad's steps under a line are kept until they make one.
            thread_local!(static REST: std::cell::Cell<i32> = const { std::cell::Cell::new(0) });
            let turned = (w.0 >> 16) as u16 as i16;
            let total = REST.get() + i32::from(turned) * 3;
            REST.set(total % WHEEL_DELTA as i32);
            let lines = -(total / WHEEL_DELTA as i32);
            SendMessageW(hwnd, EM_LINESCROLL, None, Some(LPARAM(lines as isize)));
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

#[implement(IRawElementProviderSimple)]
struct Provider {
    hwnd: HWND,
    // Updated in place when a re-render renames an element ("Volume 45%" -> "50%").
    name: std::cell::RefCell<String>,
    role: std::cell::Cell<UIA_CONTROLTYPE_ID>,
}
#[allow(non_upper_case_globals, non_snake_case)]
impl IRawElementProviderSimple_Impl for Provider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }
    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(E_NOINTERFACE.into())
    }
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match id {
            UIA_NamePropertyId => VARIANT::from(self.name.borrow().as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(self.role.get().0),
            UIA_IsKeyboardFocusablePropertyId
            | UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId => VARIANT::from(true),
            // SAFETY: no pointer dereference, compare handles on the provider's STA.
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(unsafe { GetFocus() } == self.hwnd),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: this provider is disconnected before its window is destroyed.
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}
unsafe extern "system" fn provider_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: data is the provider's COM pointer held by TextBox until after removal.
    unsafe {
        if msg == WM_NCHITTEST
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0
        {
            return LRESULT(HTTRANSPARENT as isize);
        }
        if msg == WM_GETOBJECT && l.0 as i32 == UiaRootObjectId {
            let raw = data as *mut std::ffi::c_void;
            if let Some(provider) =
                <IRawElementProviderSimple as windows::core::Interface>::from_raw_borrowed(&raw)
            {
                return UiaReturnRawElementProvider(hwnd, w, l, provider);
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

unsafe extern "system" fn colors(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: the backing receives a borrowed paint DC from its own EDIT child.
    unsafe {
        // Alt+F4 in the box: ask the window behind it. Destroyed, the box would read as empty.
        if msg == WM_CLOSE {
            if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                let _ = PostMessageW(Some(owner), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        if msg == WM_CTLCOLOREDIT {
            let dc = HDC(w.0 as _);
            let bg = COLORREF(0x003b291c);
            SetTextColor(dc, COLORREF(0x00fff3ed));
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    List,
    MenuItem,
    Button,
    CheckBox,
    Slider,
}
impl Role {
    fn id(self) -> UIA_CONTROLTYPE_ID {
        match self {
            Self::List => UIA_ListControlTypeId,
            Self::MenuItem => UIA_MenuItemControlTypeId,
            Self::Button => UIA_ButtonControlTypeId,
            Self::CheckBox => UIA_CheckBoxControlTypeId,
            Self::Slider => UIA_SliderControlTypeId,
        }
    }
}
pub(crate) struct Element(pub(crate) HWND, windows_core::ComObject<Provider>);
impl Element {
    #[cfg(test)]
    pub(crate) fn name(&self) -> String {
        self.1.name.borrow().clone()
    }
}
impl Drop for Element {
    fn drop(&mut self) {
        // SAFETY: remove the subclass before releasing its provider.
        unsafe {
            let _ = RemoveWindowSubclass(self.0, Some(provider_proc), 1);
            let _ = UiaDisconnectProvider(&self.1.to_interface::<IRawElementProviderSimple>());
            let _ = DestroyWindow(self.0);
        }
    }
}
/// Bring the accessible child windows in line with `tree`. Existing ones are
/// renamed or moved in place (a "Volume 45%" -> "50%" re-render costs microseconds,
/// not a window per element); only a changed count creates or destroys windows.
// Its own WS_VISIBLE bit: IsWindowVisible is also false while the host is hidden.
fn shown(hwnd: HWND) -> bool {
    // SAFETY: reads a style word of our own child window.
    unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 }
}
pub(crate) type Elements = std::rc::Rc<std::cell::RefCell<Vec<Element>>>;
type Entry = (String, Role, [i32; 4]);
thread_local! {
    static PENDING: std::cell::RefCell<std::collections::HashMap<usize, (Elements, Vec<Entry>)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}
pub(crate) const ACCESSIBLE_LATER: u32 = WM_APP + 0x48;
/// Queue the accessible child windows of `parent` to match `tree`. They follow from the
/// message queue, after the compositor has committed this frame: moving, showing or
/// creating child windows costs ~0.4 ms each (a page change ~10 ms) and must not
/// delay the first frame. A newer call replaces a queued one.
///
/// `scrolled`: how far (px) the rows under a node id have moved up. What has left its
/// viewport is cut to it, down to size 0, so it never lies over what is above.
pub(crate) fn elements(
    out: &Elements,
    parent: HWND,
    tree: &crate::Node,
    s: f32,
    margin: u32,
    scrolled: &dyn Fn(usize) -> Option<f32>,
) -> Result<()> {
    // Positions add up in DIP; `up` (scroll) and `clip` are px. Boxes are left, top, width,
    // height in DIP and left, top, right, bottom in px.
    struct Walk<'a> {
        list: Vec<Entry>,
        index: usize,
        s: f32,
        scrolled: &'a dyn Fn(usize) -> Option<f32>,
    }
    impl Walk<'_> {
        fn node(
            &mut self,
            n: &crate::Node,
            [x, y]: [u32; 2],
            mut up: i32,
            mut clip: Option<[i32; 4]>,
            above: [i32; 4],
        ) {
            let id = n.id(self.index);
            self.index += 1;
            let (dx, dy) = n.origin();
            let (x, y) = (x + dx, y + dy);
            if let Some(moved) = (self.scrolled)(id) {
                up += moved.round() as i32;
                // The viewport is the parent, within any viewport round it.
                let [l, t, r, b] = clip.unwrap_or(above);
                clip = Some([
                    l.max(above[0]),
                    t.max(above[1]),
                    r.min(above[2]),
                    b.min(above[3]),
                ]);
            }
            let [left, top, w, h] =
                [x, y, n.size().0, n.size().1].map(|v| (v as f32 * self.s).round() as i32);
            let top = top - up;
            let own = [left, top, left + w, top + h];
            if let Some((name, role)) = &n.accessible {
                let [mut l, mut t, mut r, mut b] = own;
                if let Some(c) = clip {
                    (l, t, r, b) = (l.max(c[0]), t.max(c[1]), r.min(c[2]), b.min(c[3]));
                }
                let rect = if r > l && b > t {
                    [l, t, r - l, b - t]
                } else {
                    [left, top, 0, 0]
                };
                self.list.push((name.clone(), *role, rect));
            }
            for child in n.children() {
                self.node(child, [x, y], up, clip, own)
            }
        }
    }
    let mut walk = Walk {
        list: Vec::new(),
        index: 0,
        s,
        scrolled,
    };
    walk.node(tree, [margin, margin], 0, None, [0, 0, i32::MAX, i32::MAX]);
    let list = walk.list;
    let queued = PENDING.with_borrow_mut(|p| p.insert(parent.0 as usize, (out.clone(), list)));
    // SAFETY: a payload-free private message to our own window.
    let posted = || unsafe { PostMessageW(Some(parent), ACCESSIBLE_LATER, WPARAM(0), LPARAM(0)) };
    if queued.is_none() && posted().is_err() {
        flush(parent)?
    }
    Ok(())
}
/// Apply `parent`'s queued accessibility now (its window procedure does on `ACCESSIBLE_LATER`).
pub(crate) fn flush(parent: HWND) -> Result<()> {
    let Some((out, list)) = PENDING.with_borrow_mut(|p| p.remove(&(parent.0 as usize))) else {
        return Ok(());
    };
    let Ok(mut out) = out.try_borrow_mut() else {
        return Ok(());
    };
    apply(&mut out, parent, &list)
}
/// A closing host drops its queued update.
pub(crate) fn forget(parent: HWND) {
    PENDING.with_borrow_mut(|p| p.remove(&(parent.0 as usize)));
}
fn apply(out: &mut Vec<Element>, parent: HWND, list: &[Entry]) -> Result<()> {
    // Surplus windows are hidden, not destroyed: a page change back and forth would
    // otherwise destroy and create ~0.4 ms per element (9 ms for 21 rows). Moves and
    // hides go out as one deferred batch.
    let still = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS;
    let mut moves = Vec::new();
    for Element(hwnd, provider) in out.iter().skip(list.len()) {
        if shown(*hwnd) {
            provider.name.borrow_mut().clear();
            moves.push((
                *hwnd,
                [0; 4],
                still | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW,
            ));
        }
    }
    for (i, (name, role, [x, y, w, h])) in list.iter().enumerate() {
        let (role, x, y, w, h) = (*role, *x, *y, *w, *h);
        if let Some(Element(hwnd, provider)) = out.get(i) {
            // SAFETY: our own child window on this STA.
            unsafe {
                let mut r = RECT::default();
                let _ = GetWindowRect(*hwnd, &mut r);
                let mut at = POINT {
                    x: r.left,
                    y: r.top,
                };
                let _ = ScreenToClient(parent, &mut at);
                let hidden = !shown(*hwnd);
                if hidden || [at.x, at.y, r.right - r.left, r.bottom - r.top] != [x, y, w, h] {
                    let show = if hidden { SWP_SHOWWINDOW } else { SWP_NOREDRAW };
                    moves.push((*hwnd, [x, y, w, h], still | show));
                }
            }
            if *provider.name.borrow() != *name {
                name.clone_into(&mut provider.name.borrow_mut());
            }
            provider.role.set(role.id());
            continue;
        }
        // SAFETY: child belongs to the same STA and is mouse transparent.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                WS_CHILD | WS_VISIBLE,
                x,
                y,
                w,
                h,
                Some(parent),
                None,
                None,
                None,
            )?;
            let element = Element(
                hwnd,
                windows_core::ComObject::new(Provider {
                    hwnd,
                    name: name.to_owned().into(),
                    role: role.id().into(),
                }),
            );
            SetWindowSubclass(
                hwnd,
                Some(provider_proc),
                1,
                windows::core::Interface::as_raw(
                    &*element.1.as_interface::<IRawElementProviderSimple>(),
                ) as usize,
            )
            .ok()?;
            out.push(element);
        }
    }
    if !moves.is_empty() {
        // SAFETY: one balanced deferred batch over our own child windows.
        unsafe {
            let mut batch = BeginDeferWindowPos(moves.len() as i32)?;
            for (hwnd, [x, y, w, h], flags) in moves {
                batch = DeferWindowPos(batch, hwnd, None, x, y, w, h, flags)?;
            }
            EndDeferWindowPos(batch)?;
        }
    }
    Ok(())
}
#[test]
fn distinct_roles() {
    assert_eq!(Role::MenuItem.id(), UIA_MenuItemControlTypeId);
    assert_ne!(Role::List.id(), Role::Button.id());
    assert_ne!(Role::List.id(), UIA_EditControlTypeId);
}
