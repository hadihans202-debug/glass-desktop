use std::{mem::size_of, time::Duration};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Dxgi::*,
        System::{ProcessStatus::*, Threading::*},
    },
    core::{Result, w},
};

pub struct Instance(HANDLE);
impl Instance {
    pub fn acquire() -> Result<Option<Self>> {
        // SAFETY: static terminated name, default security. Keep handle alive without thread ownership.
        unsafe {
            let guard = Self(CreateMutexW(None, false, w!("Local\\GlassDesktopV2"))?);
            Ok((GetLastError() != ERROR_ALREADY_EXISTS).then_some(guard))
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: sole owner of the successful CreateMutexW result.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Debug)]
pub struct ProcessSample {
    pub private_working_set: usize,
    pub resident: usize,
    pub private_commit: usize,
    pub peak_commit: usize,
    pub cpu: Duration,
}
/// Count just this process's handles for diagnostic comparisons.
pub fn handle_count() -> Result<u32> {
    let mut count = 0;
    // SAFETY: the current process pseudo-handle needs no close. Output is writable.
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count)? };
    Ok(count)
}
/// The shell owns the HUD child. Sample its existing handle without opening other processes.
pub fn child_resident(child: &std::process::Child) -> Result<usize> {
    process_resident(child)
}
fn process_resident(child: &impl std::os::windows::io::AsRawHandle) -> Result<usize> {
    use windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS;
    let mut mem = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: child owns this handle for the call and mem has the advertised size.
    unsafe {
        GetProcessMemoryInfo(
            windows::Win32::Foundation::HANDLE(child.as_raw_handle()),
            &mut mem,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )?;
    }
    Ok(mem.WorkingSetSize)
}
pub fn sample() -> Result<ProcessSample> {
    let mut mem = PROCESS_MEMORY_COUNTERS_EX2::default();
    let (mut start, mut end, mut kernel, mut user) = Default::default();
    // SAFETY: current process pseudo handle, writable FILETIMEs and full extended buffer.
    unsafe {
        let p = GetCurrentProcess();
        GetProcessMemoryInfo(
            p,
            (&raw mut mem).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        )?;
        GetProcessTimes(p, &mut start, &mut end, &mut kernel, &mut user)?;
    }
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Ok(ProcessSample {
        private_working_set: mem.PrivateWorkingSetSize,
        resident: mem.WorkingSetSize,
        private_commit: mem.PrivateUsage,
        peak_commit: mem.PeakPagefileUsage,
        cpu: Duration::from_nanos((ticks(kernel) + ticks(user)) * 100),
    })
}

/// Current process, node zero. Never enumerate or wake another adapter.
pub fn gpu_bytes(adapter: &IDXGIAdapter3) -> Result<(u64, u64)> {
    let usage = |segment| -> Result<u64> {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: borrowed live adapter and writable result for this call.
        unsafe {
            adapter.QueryVideoMemoryInfo(0, segment, &mut info)?;
        }
        Ok(info.CurrentUsage)
    };
    Ok((
        usage(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?,
        usage(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?,
    ))
}
#[test]
fn minimum_power_usage() -> Result<()> {
    // SAFETY: request a typed factory and its preferred low-power adapter only.
    let adapter: IDXGIAdapter3 = unsafe {
        CreateDXGIFactory1::<IDXGIFactory6>()?
            .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)?
    };
    println!("local/non-local bytes {:?}", gpu_bytes(&adapter)?);
    Ok(())
}
pub mod agenda;
pub mod ai_ask;
pub mod ai_door;
pub mod apps;
pub mod battery_use;
pub mod brightness;
pub mod calm;
pub mod catalog;
pub mod click_away;
pub mod companion;
pub mod cut_off;
pub mod dates;
pub mod desktop;
pub mod energy;
pub mod epic;
pub mod error_log;
pub mod file_tools;
pub mod folder_look;
pub mod friday_link;
pub mod gcal_api;
pub mod gcal_feed;
pub mod gcal_quick;
pub mod headphones;
pub mod hotkeys;
pub mod island_actions;
pub mod key_block;
pub mod login_code;
pub mod mission;
pub mod muted_talk;
pub mod notifications;
pub mod phone_qr;
pub mod phone_send;
pub mod pilot;
pub mod raw_input;
pub mod rings_door;
pub mod said_time;
pub mod search;
pub mod shot_folders;
pub mod space;
pub mod spotify;
pub mod status;
pub mod theme;
pub mod wallpaper;
pub mod when_done;
pub mod widget_data;

pub mod memory;
pub mod meter;

pub mod lyrics_paste;
pub mod lyrics_server;
pub mod pilot_data;
pub mod roman;
pub mod screen;
pub mod screentime;

pub mod system_toasts;

pub mod live;
pub mod presenter;
pub mod preview;
pub mod takeover;

pub mod dictate;
pub mod display;
pub mod mirror;
pub mod nvidia;
pub mod picker_link;
pub mod rest;
pub mod selection;
pub mod sounds;
pub mod tall;
pub mod text_look;

pub mod app_actions;
pub mod app_menus;
pub mod app_names;
pub mod app_sound;
mod bluetooth;
pub mod controls;
pub mod panel_data;
pub mod ports;
pub mod quick;
pub mod tint;
mod wifi;

/// Requested live Rust heap bytes only. Native heaps and committed pages are separate.
pub struct Counting;
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn rust_bytes() -> usize {
    LIVE.load(std::sync::atomic::Ordering::Relaxed)
}
// SAFETY: forward unchanged layouts to System and account only successful allocations.
// No allocations, logging, locks, or fallible operations on the accounting path.
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: caller supplies the allocator contract.
        let ptr = unsafe { std::alloc::System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), std::sync::atomic::Ordering::Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: same pointer and layout as the original allocation.
        unsafe { std::alloc::System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), std::sync::atomic::Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        // SAFETY: original allocation, alignment and new size unchanged.
        let p = unsafe { std::alloc::System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_add(
                new_size.wrapping_sub(layout.size()),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        p
    }
}
/// The shared V2 settings text (`%LOCALAPPDATA%\GlassV2\Settings\glass-v2-settings.txt`, made by
/// `glass_core::shared()`, which the shell calls at start); empty when absent. Never V1's file.
pub fn settings_text() -> String {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| std::path::PathBuf::from(d).join(r"GlassV2\Settings\glass-v2-settings.txt"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
}
/// `std::thread::spawn` with a name, so a busy thread can be told apart in a measurement.
pub fn named<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::thread::JoinHandle<T> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(work)
        .expect("thread")
}
