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

// A motion picture belongs exclusively to its edit. Detach and close it
// even on a scale change or an interrupted animation that never reaches end_motion.
struct EditPicture {
    visual: windows::UI::Composition::SpriteVisual,
    surface: windows::UI::Composition::CompositionDrawingSurface,
}
impl Drop for EditPicture {
    fn drop(&mut self) {
        if let Ok(parent) = self.visual.Parent()
            && let Ok(children) = parent.Children()
        {
            let _ = children.Remove(&self.visual);
        }
        let _ = self.visual.Close();
        let _ = self.surface.Close();
    }
}

/// Native single-line control. No polling or logging of the entered text.
pub struct TextBox<'a, 'ui> {
    hwnd: HWND,
    backing: HWND,
    host: &'a mut Host<'ui>,
    rect: [i32; 4],
    point: POINT,
    font: HFONT,
    snapshot: Option<(usize, EditPicture)>,
    edit_provider: IRawElementProviderSimple,
}
impl<'a, 'ui> TextBox<'a, 'ui> {
    pub fn new(host: &'a mut Host<'ui>, name: &str, rect: [i32; 4]) -> Result<Self> {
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
                WS_VISIBLE | WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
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
                rect,
                point,
                font,
                snapshot: None,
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
            SendMessageW(hwnd, EM_SETLIMITTEXT, Some(WPARAM(512)), None);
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
    pub fn sync_layout(&mut self) -> Result<bool> {
        let old = self.host.scale();
        let generation = self.host.generation;
        self.host.sync_dpi()?;
        if (generation != self.host.generation || old != self.host.scale())
            && let Some((slot, v)) = self.snapshot.take()
        {
            drop(v);
            self.begin_motion(slot)?;
        }
        let scale = self.host.scale();
        let [x, y, w, h] = self.rect.map(|v| (v as f32 * scale).round() as i32);
        let mut point = POINT {
            x: x + self.host.inset(),
            y: y + self.host.inset(),
        };
        // SAFETY: both windows are held on this STA. Replace the font before freeing its predecessor.
        unsafe {
            ClientToScreen(self.host.hwnd(), &mut point).ok()?;
            if point != self.point || old != scale {
                let flags = SWP_NOACTIVATE | SWP_NOZORDER;
                SetWindowPos(self.backing, None, point.x, point.y, w, h, flags)?;
                SetWindowPos(self.hwnd, None, 0, 0, w, h, flags)?;
                self.point = point;
            }
            if old != scale {
                let font = Self::font(scale);
                SendMessageW(
                    self.hwnd,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
                let _ = DeleteObject(self.font.into());
                self.font = font;
            }
        }
        Ok(old != scale)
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
    /// Bracket a panel animation with begin_motion and end_motion. The snapshot
    /// belongs to the edit slot and inherits its parent's compositor transform.
    pub fn begin_motion(&mut self, slot: usize) -> Result<()> {
        if self.snapshot.is_some() {
            return Ok(());
        }
        let layer = self.host.layer(slot)?;
        let c = layer.Compositor()?;
        let v = c.CreateSpriteVisual()?;
        v.SetSize(layer.Size()?)?;
        let ui = self.host.ui;
        let width = self.rect[2] as u32;
        let text = ui.label(
            &String::from_utf16_lossy(&self.text()),
            16.,
            400,
            width,
            false,
            0xffedf3ff,
        )?;
        let plate = crate::Node::leaf(
            width,
            self.rect[3] as u32,
            crate::Paint::Rect {
                argb: 0xff1c293b,
                radius: 0.,
                border: None,
            },
        )?;
        let tree = crate::Node::group(
            crate::Flow::Stack,
            0,
            0,
            crate::Align::Start,
            vec![plate, text],
        )?;
        let surface = ui.raster(&tree, self.host.scale())?;
        v.SetBrush(&c.CreateSurfaceBrushWithSurface(&surface)?)?;
        layer.Children()?.InsertAtTop(&v)?;
        self.snapshot = Some((slot, EditPicture { visual: v, surface }));
        // SAFETY: hide only the textbox backing on our STA.
        unsafe {
            let _ = ShowWindow(self.backing, SW_HIDE);
        }
        Ok(())
    }
    pub fn end_motion(&mut self) -> Result<()> {
        self.sync_layout()?;
        if let Some((_, v)) = self.snapshot.take() {
            drop(v);
            if self.host.visible() {
                self.show()
            }
        }
        Ok(())
    }
    pub fn show(&self) {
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
        let mut text = vec![0; 513];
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
    let split = |i: usize| {
        i > 0
            && i < text.len()
            && (0xd800..=0xdbff).contains(&text[i - 1])
            && (0xdc00..=0xdfff).contains(&text[i])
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
        drop(self.snapshot.take());
        // SAFETY: remove our annotations before destroying the edit and freeing its font.
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(provider_proc), 1);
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
pub(crate) fn elements(
    out: &Elements,
    parent: HWND,
    tree: &crate::Node,
    s: f32,
    margin: u32,
) -> Result<()> {
    fn walk(list: &mut Vec<Entry>, n: &crate::Node, s: f32, x: u32, y: u32) {
        let (dx, dy) = n.origin();
        let (x, y) = (x + dx, y + dy);
        if let Some((name, role)) = &n.accessible {
            let rect = [x, y, n.size().0, n.size().1].map(|v| (v as f32 * s).round() as i32);
            list.push((name.clone(), *role, rect));
        }
        for child in n.children() {
            walk(list, child, s, x, y)
        }
    }
    let mut list = Vec::new();
    walk(&mut list, tree, s, margin, margin);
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
