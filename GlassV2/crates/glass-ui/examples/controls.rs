use glass_ui::diagnostics::{CONTENT, VIEW, panel};
use glass_ui::*;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::Result,
};
fn main() -> Result<()> {
    let live = std::env::args().nth(1).as_deref() == Some("--live");
    let ui = Ui::new()?;
    let tree = panel(&ui)?;
    let mut host = ui.host(Kind::Panel, &tree, if live { 0 } else { 100 }, false)?;
    let mut s = host.scale();
    let mut scroll = Scroll::attach(&host, VIEW, CONTENT)?;
    let field = &tree.children()[1].children()[1];
    let y = 16 + field.origin().1 as i32;
    let mut edit = TextBox::new(&mut host, "Test text", [16, y, 368, 32])?;
    let motion = Motion::resolve(
        Preset::Snappy,
        "scroll",
        |_| None,
        windows_motion()?,
        false,
        false,
    );
    let hwnd = edit.host().hwnd();
    if !live {
        assert!(!edit.host().visible());
        assert!(!edit.sync_layout()?);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(scroll.drag_to(bad).is_err());
            assert!(scroll.drag_by(bad, 1., motion).is_err());
            assert!(scroll.drag_by(0., bad, motion).is_err());
            assert!(scroll.scroll_by(bad, motion).is_err());
            assert!(scroll.wheel(1, true, bad, motion).is_err());
            assert!(
                scroll
                    .scroll_by(
                        1.,
                        Motion {
                            speed: bad,
                            ..motion
                        }
                    )
                    .is_err()
            );
        }
        assert_eq!(scroll.drag_by(0., -1., motion)?, -1.);
        scroll.scroll_by(80., motion)?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(650) {
            let mut msg = MSG::default();
            // SAFETY: pump the hidden test STA to observe compositor updates.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if (scroll.position()? - 80.).abs() < 0.1 {
                break;
            }
            Input::wait(edit.host(), Duration::from_millis(50))?;
        }
        println!("hidden position {}", scroll.position()?);
        assert!((scroll.position()? - 80.).abs() < 0.1);
        assert_eq!(scroll.limit(), 1680.);
        assert!(edit.text().is_empty());
        edit.begin_motion(1005)?;
        ui.simulate_replacement()?;
        edit.sync_layout()?;
        edit.end_motion()?;
        assert!(!edit.host().visible());
        println!("hidden controls ready");
        return Ok(());
    }
    let start = Instant::now();
    let timeout = Duration::from_secs(180);
    let mut drag = None;
    let mut last_pos = 0;
    let mut last_focus = HWND::default();
    let mut wheel = 0;
    let mut precise = 0;

    let mut snapshot: Option<(Transform, Instant, bool)> = None;
    let mut context = 0;
    let mut changed = 0;
    let initial = windows::core::w!("Sample");
    // SAFETY: set fixed demonstration text before the panel is shown.
    unsafe {
        SetWindowTextW(edit.hwnd(), initial)?;
    }
    let mut n = 6;
    edit.host().layer(1003)?.SetOpacity(0.)?;
    edit.host().layer(1004)?.SetOpacity(0.)?;
    let mut selected = false;
    // SAFETY: dispatch only this STA's queue, with keyboard routing limited to our two windows.
    unsafe {
        let before = GetForegroundWindow();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        edit.show();
        println!(
            "ready focus_preserved={} scale={s}",
            before == GetForegroundWindow()
        );
        'run: while edit.host().visible() && start.elapsed() < timeout {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let editor = msg.hwnd == edit.hwnd();
                if editor || msg.hwnd == hwnd {
                    let py = (msg.lParam.0 >> 16) as i16 as i32;
                    match msg.message {
                        WM_KEYDOWN => {
                            let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
                            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                            match vk {
                                VK_RETURN if editor => {
                                    edit.focus(false)?;
                                    continue;
                                }
                                VK_ESCAPE => break 'run,
                                VK_F2 if !editor && snapshot.is_none() => {
                                    println!("snapshot=begin");
                                    edit.begin_motion(1005)?;
                                    let layer = edit.host().layer(1005)?;
                                    let mut spring = Transform::new(layer)?;
                                    spring.target(
                                        [
                                            (field.origin().0 as f32 + 12.) * s,
                                            field.origin().1 as f32 * s,
                                        ],
                                        [1., 1.],
                                        motion,
                                    )?;
                                    snapshot = Some((spring, Instant::now(), false));
                                    continue;
                                }
                                VK_F3 if !editor => {
                                    ui.simulate_replacement()?;
                                    println!("replacement=requested");
                                    continue;
                                }
                                VK_TAB => {
                                    edit.focus(!editor)?;
                                    continue;
                                }
                                _ if editor && edit.key(vk, ctrl) => {
                                    println!("selection={}", edit.selected());
                                    continue;
                                }
                                _ if !editor => {
                                    let d = match vk {
                                        VK_UP => -40. * s,
                                        VK_DOWN => 40. * s,
                                        VK_NEXT => 236. * s,
                                        VK_PRIOR => -236. * s,
                                        VK_HOME => -scroll.limit(),
                                        VK_END => scroll.limit(),
                                        _ => 0.,
                                    };
                                    if d != 0. {
                                        scroll.scroll_by(d, motion)?;
                                        continue;
                                    }
                                }
                                _ => {}
                            }
                        }
                        WM_RBUTTONUP if !editor => {
                            context += 1;
                            println!("context={context}");
                            continue;
                        }
                        WM_MOUSEWHEEL => {
                            let mut delta = ((msg.wParam.0 >> 16) as i16) as i32;
                            let fine = delta % 120 != 0;
                            let mut next = MSG::default();
                            while PeekMessageW(&mut next, None, 0, 0, PM_NOREMOVE).as_bool()
                                && next.hwnd == msg.hwnd
                                && next.message == WM_MOUSEWHEEL
                                && fine
                            {
                                let d = ((next.wParam.0 >> 16) as i16) as i32;
                                if d.signum() != delta.signum() || d % 120 == 0 {
                                    break;
                                }
                                if !PeekMessageW(&mut next, None, 0, 0, PM_REMOVE).as_bool() {
                                    break;
                                }
                                delta += d;
                                wheel += 1;
                            }
                            wheel += 1;
                            if fine {
                                precise += 1
                            }
                            scroll.wheel(delta, fine, s, motion)?;
                            if wheel == 1 {
                                println!("wheel active")
                            }
                            continue;
                        }
                        WM_LBUTTONDOWN if editor => {
                            edit.focus(true)?;
                        }
                        WM_LBUTTONDOWN if !editor && py < ((y + 34) as f32 * s) as i32 => {
                            edit.focus(true)?;
                            continue;
                        }
                        WM_LBUTTONDOWN if !editor => {
                            edit.focus(false)?;
                            SetCapture(hwnd);
                            drag = Some((py, scroll.position()?));
                        }
                        WM_MOUSEMOVE if GetCapture() == hwnd => {
                            if let Some((origin, pos)) = drag {
                                scroll.drag_by(pos, (origin - py) as f32, motion)?;
                            }
                        }
                        WM_LBUTTONUP if GetCapture() == hwnd => {
                            ReleaseCapture()?;
                            drag = None;
                        }
                        _ => {}
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if editor {
                    let len = GetWindowTextLengthW(edit.hwnd());
                    if n != len {
                        changed += 1;
                        n = len;
                        println!("edits={changed}")
                    }
                    let active = edit.selected();
                    if active != selected {
                        selected = active;
                        println!("selection={active}")
                    }
                }
            }
            if edit.sync_layout()? {
                let y = scroll.position()? / s;
                s = edit.host().scale();
                scroll.resize(edit.host(), VIEW, CONTENT)?;
                scroll.drag_to(y * s)?;
                drag = None;
            }
            let focus = GetFocus();
            if focus != last_focus {
                let current = if focus == hwnd {
                    1004
                } else if focus == edit.hwnd() {
                    1003
                } else {
                    1002
                };
                for id in 1002..=1004 {
                    edit.host()
                        .layer(id)?
                        .SetOpacity(if id == current { 1. } else { 0. })?;
                }
                edit.host().tint(
                    1,
                    match current {
                        1003 => 0xff134235,
                        1004 => 0xff164c72,
                        _ => 0xee101d2c,
                    },
                    motion,
                )?;

                println!(
                    "focus={}",
                    if focus == hwnd {
                        "list"
                    } else if focus == edit.hwnd() {
                        "edit"
                    } else {
                        "away"
                    }
                );
                last_focus = focus;
            }
            let p = scroll.position()?.round() as i32;
            if p != last_pos {
                println!("scroll_px={p}");
                last_pos = p
            }
            if let Some((spring, since, returning)) = &mut snapshot {
                if !*returning && since.elapsed() >= Duration::from_millis(900) {
                    spring.target(
                        [field.origin().0 as f32 * s, field.origin().1 as f32 * s],
                        [1., 1.],
                        motion,
                    )?;
                    *returning = true;
                } else if *returning && since.elapsed() >= Duration::from_millis(1800) {
                    edit.end_motion()?;
                    println!("snapshot=end");
                    snapshot = None;
                }
            }
            Input::wait(edit.host(), Duration::from_millis(200))?;
        }
    }
    println!("closed wheel={wheel} fine_batches={precise} context={context} edits={changed}");
    Ok(())
}
