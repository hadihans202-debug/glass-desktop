//! Planner and repair, ported from V1 ModePicker.cs (`Gemini`, `Scrub`, `Check`, the plan flow).
//! Suggestions and findings are data; nothing changes until the UI calls `plan::apply` or
//! `check::run_fix`, and both refuse in preview. See specs/modepicker.md.
//!
//! The UI fills a `Machine` from core/hw/stats, then (off the UI thread):
//! `plan::suggest` -> review `Plan.steps[].selected` -> `plan::apply`, and
//! `check::collect` -> `check::ask` -> `check::run_fix` per confirmed finding.
pub mod ai;
pub mod check;
pub mod plan;
pub mod scrub;
pub(crate) mod sys;

pub(crate) const DOT: &str = " · ";

/// Never perform a change in `Preview`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    Live,
    Preview,
}

/// A running app, as stats measures it (V1 `Hog`).
pub use crate::stats::Hog;

/// The internal screen, when G-Helper doesn't manage its rate (screen_auto off).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Panel {
    pub device: String,
    /// Current rate, 0 when unknown.
    pub hz: i32,
    /// Ascending.
    pub rates: Vec<i32>,
}

/// What the planner and the check read: filled by the UI from core/hw/stats.
#[derive(Debug, Clone, Default)]
pub struct Machine {
    pub on_ac: bool,
    pub percent: i32,
    pub cpu_total: f64,
    pub ram_load: i32,
    /// G-Helper's performance_mode slot (0 Balanced, 1 Turbo, 2 Silent, others custom).
    pub mode: i32,
    /// 0 Eco, 1 Standard, 2 Ultimate, -1 unknown.
    pub gpu_mode: i32,
    pub charge_limit: i32,
    /// A trip or calibration holds the charge limit: the plan leaves it alone.
    pub charge_held: bool,
    /// The "Plugged In" / "Max Battery" custom modes' slots (-1 none) and whether each has a hotkey.
    pub work_slot: i32,
    pub work_key: bool,
    pub max_battery_slot: i32,
    pub max_battery_key: bool,
    pub panel: Option<Panel>,
    /// Busiest by CPU, biggest by memory (windowed apps only), and apps on the RTX.
    pub cpu: Vec<Hog>,
    pub mem: Vec<Hog>,
    pub gpu_apps: Vec<Hog>,
    /// The app in front, never asked to close.
    pub active_app: String,
    /// Apps the owner told Optimise to leave open.
    pub kept: Vec<String>,
    pub game_running: bool,
    /// °C, 0 when unreadable.
    pub cpu_temp: i32,
}
