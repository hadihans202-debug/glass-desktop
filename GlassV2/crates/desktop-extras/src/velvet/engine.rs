//! Local Wallpaper Engine export. The renderer needs only the solar calendar,
// artwork and numeric preferences. No access to Glass settings from the web page.
use crate::appearance::{Sun, city, event};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Win32::System::Registry::*,
    core::{HSTRING, w},
};

fn running() -> Option<PathBuf> {
    for view in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
        let mut data = [0u16; 1024];
        let mut bytes = std::mem::size_of_val(&data) as u32;
        // SAFETY: V1's fixed machine-wide Steam registration. Size is in bytes.
        let read = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 431960"),
                w!("InstallLocation"),
                RRF_RT_REG_SZ | view,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if read.is_err() {
            continue;
        }
        let Some(end) = data.iter().position(|v| *v == 0) else {
            continue;
        };
        let root = PathBuf::from(HSTRING::from_wide(&data[..end]).to_os_string());
        if !root.is_absolute() {
            continue;
        }
        for name in ["wallpaper64.exe", "wallpaper32.exe"] {
            let path = root.join(name);
            if path.is_file() && glass_sys::desktop::running_image(&path.to_string_lossy()) {
                return Some(path);
            }
        }
    }
    None
}
fn hours(s: Sun) -> f64 {
    match s {
        Sun::At(h) => h,
        Sun::Never => -1.,
        Sun::Always => -2.,
    }
}
fn page(s: &glass_core::Settings, art: &str, motion: u8, oled: bool, policy: &str) -> String {
    use std::fmt::Write;
    let (lat, lon) = city(s);
    let mut html = String::with_capacity(art.len() + 32000);
    html.push_str(r#"<!doctype html><meta charset="utf-8"><title>Velvet</title>
<style>body{margin:0;background:#000;overflow:hidden}canvas{display:block;width:100vw;height:100vh}</style>
<canvas></canvas><script id="shader" type="x-shader/x-fragment">#version 300 es
precision highp float;
uniform sampler2D tex;
uniform vec2 fit;
uniform float t,amp,night,sun,blue,oled,phase,morning,protection,light;
in vec2 uv;
out vec4 color;
float saturate(float a){return clamp(a,0.,1.);}
void main(){"#);
    html.push_str(include_str!(concat!(env!("OUT_DIR"), "/velvet.glsl")));
    html.push_str("color=vec4(clamp(rgb*(1.-roll)*light,0.,1.),1.);}</script><script>'use strict';const art='data:image/jpeg;base64,");
    html.push_str(art);
    html.push_str("';const solar=[");
    for d in 1..=366 {
        let _ = write!(
            html,
            "[{:.6},{:.6}],",
            hours(event(d as f64, lat, lon, true)),
            hours(event(d as f64, lat, lon, false))
        );
    }
    let _ = write!(
        html,
        "];const opts={{motion:{},protect:{oled},saver:{},still:{},limit:30}};",
        motion.min(100),
        policy != "normal",
        policy == "still"
    );
    html.push_str(include_str!("engine.js"));
    html.push_str("</script>");
    html
}
fn publish(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut f = std::fs::File::create_new(&tmp)?;
    f.write_all(bytes)?;
    drop(f);
    std::fs::rename(tmp, dir.join(name))
}
pub struct Options {
    pub preview: bool,
    pub motion: u8,
    pub oled: bool,
    pub policy: String,
}
fn blocked() -> bool {
    glass_sys::desktop::game_holds_screen()
        || glass_sys::desktop::game_foreground_with(&glass_sys::desktop::manual_games(
            &glass_sys::settings_text(),
        ))
}
fn export(opts: &Options, encode: fn(&[u8]) -> String) -> Result<PathBuf, &'static str> {
    let s = glass_core::shared().map_err(|_| "Could not read Glass settings.")?;
    let root = glass_core::settings_dir().ok_or("Settings unavailable.")?;
    let art = root.join("Velvet.jpg");
    let embedded = include_bytes!(concat!(env!("OUT_DIR"), "/velvet.jpg"));
    let local = if art.exists() {
        if art.metadata().map_or(true, |m| m.len() > 32 * 1024 * 1024) {
            return Err("Check the Velvet picture size.");
        }
        Some(std::fs::read(art).map_err(|_| "Cannot read Velvet artwork.")?)
    } else {
        None
    };
    let bytes = local.as_deref().unwrap_or(embedded);
    if bytes.is_empty() {
        return Err("No Velvet artwork available.");
    }
    let html = page(&s, &encode(bytes), opts.motion, opts.oled, &opts.policy);
    let dir = root
        .join("WallpaperEngine")
        .join(if opts.preview { "Preview" } else { "Velvet" });
    let error = "Could not save the local wallpaper.";
    std::fs::create_dir_all(&dir).map_err(|_| error)?;
    publish(&dir, "index.html", html.as_bytes()).map_err(|_| error)?;
    publish(
        &dir,
        "project.json",
        br#"{"title":"Velvet","type":"web","file":"index.html"}"#,
    )
    .map_err(|_| error)?;
    Ok(dir.join("project.json"))
}
pub fn launch(opts: Options, encode: fn(&[u8]) -> String) -> Result<&'static str, &'static str> {
    if blocked() {
        return Err("Wait until fullscreen ends.");
    }
    let exe = running().ok_or("Start Wallpaper Engine in Steam first.")?;
    let file = export(&opts, encode)?;
    if blocked() {
        return Err("Wait until fullscreen ends.");
    }
    let mut cmd = Command::new(exe);
    cmd.args(["-control", "openWallpaper", "-file"]).arg(file);
    if opts.preview {
        cmd.args([
            "-playInWindow",
            "Glass Velvet Preview",
            "-width",
            "960",
            "-height",
            "600",
        ]);
    }
    let mut child = cmd
        .spawn()
        .map_err(|_| "Could not open Wallpaper Engine.")?;
    for _ in 0..100 {
        if let Ok(Some(status)) = child.try_wait() {
            if !status.success() {
                return Err("Wallpaper Engine rejected the request.");
            }
            return Ok(if opts.preview {
                "Preview requested in a separate window."
            } else {
                "Sent to Wallpaper Engine. Apply again after edits."
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err("Wallpaper Engine did not confirm. Check the desktop.")
}
#[test]
fn calendar_export_is_bounded_and_offline() -> crate::Result<()> {
    let s = glass_core::shared()?;
    let html = page(&s, "", 255, true, "still");
    assert_eq!(
        html.split("const solar=[")
            .nth(1)
            .ok_or("calendar")?
            .split("];const")
            .next()
            .ok_or("end")?
            .matches("],")
            .count(),
        366
    );
    assert!(html.contains("motion:100,protect:true,saver:true,still:true"));
    // WebGL retains the entire mip chain. The native soft view starts at level six.
    assert!(html.contains("textureLod(tex,q,6.6)"));
    assert!(!html.contains("SampleLevel") && !html.contains("http:") && !html.contains("https:"));
    Ok(())
}
