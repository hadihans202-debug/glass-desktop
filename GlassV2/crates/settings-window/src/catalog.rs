//! Every setting the window shows: pages, sections, rows and search.
#[derive(Debug, PartialEq)]
pub enum Ctl {
    Switch(bool),
    #[allow(dead_code)] // the checklist control stays for future multi-select rows
    Check(bool),
    /// (label, stored value) pairs and the default value.
    Choice(&'static [(&'static str, &'static str)], &'static str),
    Slider {
        min: u32,
        max: u32,
        def: u32,
        unit: &'static str,
    },
    Colours,
    /// A button; the action is named by the row key.
    Button(&'static str),
    /// Read-only text; empty means "show the stored value".
    Info(&'static str),
    /// One line of text (a name, a path); the default.
    Text(&'static str),
    /// Entries stored as base64 of UTF-8 lines; the default entries, one per line.
    List(&'static str),
    /// A value kept in Windows Credential Manager under the row key (the target name).
    Secret,
}
#[derive(Debug, PartialEq)]
pub struct Row {
    pub key: &'static str,
    pub title: &'static str,
    pub caption: &'static str,
    pub ctl: Ctl,
}
pub struct Section {
    pub header: &'static str,
    pub rows: &'static [Row],
}
#[derive(Clone, Copy)]
pub struct Page {
    pub name: &'static str,
    pub glyph: char,
    pub color: u32,
    /// Sidebar group break before this page.
    pub group: bool,
    pub words: &'static str,
    pub sections: &'static [Section],
}
const fn sw(key: &'static str, title: &'static str, caption: &'static str, def: bool) -> Row {
    Row {
        key,
        title,
        caption,
        ctl: Ctl::Switch(def),
    }
}
/// A surface's own glass level, or the Glass slider's.
const LEVELS: &[(&str, &str)] = &[
    ("Same as Glass", "follow"),
    ("Liquid", "0"),
    ("Between", "50"),
    ("Frosted", "100"),
];
const fn ch(
    key: &'static str,
    title: &'static str,
    caption: &'static str,
    options: &'static [(&'static str, &'static str)],
    def: &'static str,
) -> Row {
    Row {
        key,
        title,
        caption,
        ctl: Ctl::Choice(options, def),
    }
}
const fn anim(id: &'static str, title: &'static str, caption: &'static str) -> Row {
    sw(id, title, caption, true)
}
const fn slider(
    key: &'static str,
    title: &'static str,
    caption: &'static str,
    (min, max, def): (u32, u32, u32),
    unit: &'static str,
) -> Row {
    Row {
        key,
        title,
        caption,
        ctl: Ctl::Slider {
            min,
            max,
            def,
            unit,
        },
    }
}
const fn info(key: &'static str, title: &'static str, text: &'static str) -> Row {
    Row {
        key,
        title,
        caption: "",
        ctl: Ctl::Info(text),
    }
}
const fn button(
    key: &'static str,
    title: &'static str,
    caption: &'static str,
    label: &'static str,
) -> Row {
    Row {
        key,
        title,
        caption,
        ctl: Ctl::Button(label),
    }
}
const fn sec(header: &'static str, rows: &'static [Row]) -> Section {
    Section { header, rows }
}
const FOCUS: &[(&str, &str)] = &[
    ("Off", ""),
    ("Do Not Disturb", "dnd"),
    ("Work", "work"),
    ("Gaming", "gaming"),
    ("Sleep", "sleep"),
];
// Schedules as V1 stores them: on|days Monday first|from|to (minutes). Off keeps V1's default times.
// shortcut: presets only; a custom V1 time shows as the first choice. Add a time picker if the owner wants one.
const WORK: &[(&str, &str)] = &[
    ("Off", "0|1111100|540|1020"),
    ("Weekdays 9\u{2013}5", "1|1111100|540|1020"),
    ("Weekdays 8\u{2013}6", "1|1111100|480|1080"),
];
const SLEEP: &[(&str, &str)] = &[
    ("Off", "0|1111111|1380|420"),
    ("11 PM\u{2013}7 AM", "1|1111111|1380|420"),
    ("10 PM\u{2013}6 AM", "1|1111111|1320|360"),
    ("12\u{2013}8 AM", "1|1111111|0|480"),
];
const DND: &[(&str, &str)] = &[
    ("Off", "0|1111111|1320|420"),
    ("10 PM\u{2013}7 AM", "1|1111111|1320|420"),
    ("Weekends", "1|0000011|0|0"),
];
const SHORT_LONG: &[(&str, &str)] = &[("Short", "short"), ("Long", "long"), ("Off", "off")];
const CORNER: &[(&str, &str)] = &[
    ("Off", "off"),
    ("Desktop", "desktop"),
    ("Mission", "mission"),
    ("Apps", "apps"),
    ("Alerts", "nc"),
    ("Lock", "lock"),
    ("Screen off", "screenoff"),
];
/// Glass colour table shared with the bar, Dock and Notification Center.
pub const COLOURS: [(&str, &str); 10] = [
    ("Default", "default"),
    ("Clear frost", "frost"),
    ("Graphite", "graphite"),
    ("Ocean", "ocean"),
    ("Teal", "teal"),
    ("Mint", "mint"),
    ("Lavender", "lavender"),
    ("Rose", "rose"),
    ("Sunset", "sunset"),
    ("Ruby", "ruby"),
];
static BUILT_IN: &[Page] = &[
    Page {
        name: "General",
        glyph: '\u{e713}',
        color: 0xff8e8e93,
        group: false,
        words: "startup sign in sound battery power weather",
        sections: &[
            sec(
                "",
                &[
                    sw("autostart", "Start Glass when you sign in", "", true),
                    sw(
                        "volume_click",
                        "Volume click",
                        "A soft click when the volume changes",
                        false,
                    ),
                    sw(
                        "whats_new",
                        "What's New after updates",
                        "A short card the first time a new build starts",
                        true,
                    ),
                ],
            ),
            sec("Weather", &[info("weather_city", "Weather city", "")]),
        ],
    },
    Page {
        name: "Appearance",
        glyph: '\u{e790}',
        color: 0xff0a84ff,
        group: false,
        words: "dark light theme glass colour color tint material frosted liquid transparency",
        sections: &[
            sec(
                "",
                &[
                    ch(
                        "appearance",
                        "Appearance",
                        "Auto: light from sunrise to sunset",
                        &[("Light", "light"), ("Dark", "dark"), ("Auto", "auto")],
                        "dark",
                    ),
                    sw(
                        "oled_protection",
                        "OLED protection",
                        "Black bar, pixel shift, dimming and soft highlights",
                        true,
                    ),
                ],
            ),
            sec(
                "Glass",
                &[
                    Row {
                        key: "glass_colour",
                        title: "Glass colour",
                        caption: "",
                        ctl: Ctl::Colours,
                    },
                    slider(
                        "glass_level",
                        "Glass",
                        "0 liquid: clear, bent edges. 100 frosted: soft and milky",
                        (0, 100, 0),
                        "",
                    ),
                    sw(
                        "glass_lens_big",
                        "Liquid Glass",
                        "Dock, menus, notifications and popups on AC",
                        false,
                    ),
                    slider(
                        "glass_lens_strength",
                        "Glass strength",
                        "Bending requires local sampling",
                        (1, 100, 75),
                        "%",
                    ),
                    sw(
                        "glass_lens_sample",
                        "Sample behind panels locally",
                        "Reopen panels to apply. Never saved. Pauses during sharing.",
                        false,
                    ),
                    ch("glass_level_dock", "Dock glass", "", LEVELS, "follow"),
                    ch("glass_level_apps", "Apps glass", "", LEVELS, "follow"),
                    ch("glass_level_games", "Games glass", "", LEVELS, "follow"),
                    ch("glass_level_bar", "Menu bar glass", "", LEVELS, "follow"),
                    ch(
                        "glass_level_menus",
                        "Menus and panels glass",
                        "",
                        LEVELS,
                        "follow",
                    ),
                    sw(
                        "iphone_style",
                        "Continuous corners",
                        "Smoother, squircle corners on every glass surface",
                        false,
                    ),
                    sw(
                        "highlights",
                        "Glass highlights",
                        "A soft light on the edges of glass (next time a panel opens)",
                        true,
                    ),
                    sw(
                        "solid_glass",
                        "Reduce transparency",
                        "Solid panels instead of see-through glass",
                        false,
                    ),
                ],
            ),
            sec(
                "Icon Colours",
                &[
                    sw(
                        "icon_color",
                        "Colourful icons",
                        "Off: every icon in one ink colour, as on a Mac",
                        true,
                    ),
                    sw(
                        "icon_color_dock_download",
                        "Downloads in colour",
                        "The Dock's downloads indicator",
                        true,
                    ),
                ],
            ),
        ],
    },
    Page {
        name: "Animations",
        glyph: '\u{e768}',
        color: 0xffff2d55,
        group: false,
        words: "motion reduce speed fps battery games springs",
        sections: &[
            sec(
                "",
                &[
                    sw(
                        "anim",
                        "Animations",
                        "Off: everything shows and hides at once",
                        true,
                    ),
                    sw(
                        "reduce_motion",
                        "Reduce motion",
                        "No bounces or springs: things fade instead",
                        false,
                    ),
                    sw(
                        "anim_follow_windows",
                        "Follow Windows animation effects",
                        "Off in Windows means off here too",
                        true,
                    ),
                    sw(
                        "anim_battery_simple",
                        "Simple animations on battery",
                        "Live loops stop and springs settle faster until you plug in",
                        true,
                    ),
                    sw(
                        "anim_game_pause",
                        "Pause animations during games",
                        "Nothing animates while a game is in front",
                        true,
                    ),
                    ch(
                        "anim_live_fps",
                        "Live animations",
                        "Charging pulse, Wi-Fi search, music bars. 15 fps uses half the CPU",
                        &[("15 fps", "15"), ("30 fps", "30")],
                        "30",
                    ),
                ],
            ),
            sec(
                "Glass and Windows",
                &[
                    anim(
                        "anim_menus",
                        "Menus and dropdowns",
                        "Scale and fade from the top edge",
                    ),
                    anim(
                        "anim_windows",
                        "Other windows",
                        "Settings, Games and prompts",
                    ),
                    anim(
                        "anim_settings_page",
                        "Settings page change",
                        "The highlight glides, the page slides in",
                    ),
                    anim("anim_switches", "Switches", "A stretchy knob"),
                    anim(
                        "anim_checkbox",
                        "Checkboxes",
                        "A bounce while the tick draws",
                    ),
                    anim("anim_buttons", "Button press", "A spring press"),
                    anim("anim_scroll", "Scrolling", "Momentum and soft edges"),
                    anim(
                        "anim_glass_colour",
                        "Glass colour change",
                        "The glass crossfades to the new colour",
                    ),
                ],
            ),
            sec(
                "Menu Bar",
                &[
                    anim("anim_press", "Island press", "A spring press"),
                    anim(
                        "anim_island",
                        "Island grows",
                        "A smooth morph, no overshoot",
                    ),
                    anim(
                        "anim_live_bubbles",
                        "Activity bubbles",
                        "Bubbles fan out beside the island",
                    ),
                    anim(
                        "anim_battery_charge",
                        "Battery while charging",
                        "A gentle pulse while it charges (live)",
                    ),
                    anim(
                        "anim_volume",
                        "Volume change",
                        "The speaker's waves step in",
                    ),
                    anim(
                        "anim_brightness",
                        "Brightness change",
                        "The sun's rays spin and grow",
                    ),
                    anim(
                        "anim_wifi_search",
                        "Wi-Fi searching",
                        "The arcs light in turn (live)",
                    ),
                    anim("anim_bt_on", "Bluetooth turning on", "Pops in"),
                    anim(
                        "anim_bt_search",
                        "Bluetooth connecting",
                        "Two rings ripple out (live)",
                    ),
                    anim(
                        "anim_bt_connected",
                        "Bluetooth connected",
                        "Turns blue with a pop",
                    ),
                    anim(
                        "anim_battery_color",
                        "Battery colour",
                        "Crossfades green, orange and red",
                    ),
                    anim(
                        "anim_power_mode",
                        "Power mode icon",
                        "Shrinks, turns and springs back",
                    ),
                    anim(
                        "anim_cc_toggles",
                        "Control Center toggles",
                        "A spring press",
                    ),
                    anim(
                        "anim_cc_edit",
                        "Control Center editing",
                        "Tiles wobble while you arrange them",
                    ),
                    anim(
                        "anim_clock",
                        "Clock minute change",
                        "Only the changed digits roll",
                    ),
                    anim(
                        "anim_privacy",
                        "Mic and camera in use",
                        "A glow ring around the dot (live)",
                    ),
                    anim("anim_focus", "Focus", "The sun spins into the moon"),
                    anim(
                        "anim_now_bars",
                        "Now Playing bars",
                        "Four bars at their own pace (live)",
                    ),
                    anim(
                        "anim_friday_listen",
                        "FRIDAY listening",
                        "A ring pulses around her island (live)",
                    ),
                ],
            ),
            sec(
                "Dock",
                &[
                    anim("anim_layout", "Dock layout", "Icons glide to make room"),
                    anim(
                        "anim_dock_launch",
                        "App launch",
                        "A bounce until its window appears",
                    ),
                    anim(
                        "anim_dock_magnify",
                        "Magnification",
                        "A subtle 1.3x under the pointer",
                    ),
                    anim(
                        "anim_minimize",
                        "Minimise window",
                        "Genie into its Dock icon",
                    ),
                    anim(
                        "anim_bell",
                        "New notification",
                        "The app's icon rings like a bell",
                    ),
                    anim(
                        "anim_download",
                        "Downloads",
                        "A ring fills, then a green tick (live)",
                    ),
                    anim(
                        "anim_trash",
                        "Trash",
                        "Squashes when something is dropped in",
                    ),
                ],
            ),
            sec(
                "Desktop and Notifications",
                &[
                    anim("anim_spotlight", "Spotlight", "Scales in with a fade"),
                    anim(
                        "anim_apps_open",
                        "Apps grid opening",
                        "Icons grow in, row by row",
                    ),
                    anim(
                        "anim_mission",
                        "Mission Control",
                        "Windows glide to the grid and back",
                    ),
                    anim("anim_screenshot", "Screenshot", "A flash, then a thumbnail"),
                    anim(
                        "anim_banner",
                        "Notification banner",
                        "Springs in from the edge",
                    ),
                    anim(
                        "anim_nc_open",
                        "Notification Center",
                        "Slides in, rows follow",
                    ),
                    anim("anim_nc_clear", "Clearing notifications", "Cards fold away"),
                    anim("anim_widgets", "Widgets", "Month slides and today's glow"),
                    anim(
                        "anim_widgets_in",
                        "Widgets appearing",
                        "One after another, rising",
                    ),
                    anim(
                        "anim_widget_refresh",
                        "Widget refresh",
                        "The content dips as it updates",
                    ),
                ],
            ),
        ],
    },
    Page {
        name: "Menu Bar",
        glyph: '\u{e700}',
        color: 0xff0a84ff,
        group: true,
        words: "bar islands pills clock date time battery wifi bluetooth sound icons status tray",
        sections: &[
            sec(
                "",
                &[ch(
                    "bar_style",
                    "Style",
                    "Automatic: islands on the desktop, a full bar when an app is maximised",
                    &[
                        ("Islands", "islands"),
                        ("Automatic", "auto"),
                        ("Full bar", "full"),
                    ],
                    "islands",
                )],
            ),
            sec(
                "Island Look",
                &[
                    ch(
                        "bar_island_look",
                        "Look",
                        "One look for the whole bar",
                        &[
                            ("Default", "default"),
                            ("Light pills", "light"),
                            ("Outlined glass", "outlined"),
                            ("Status bubbles", "bubbles"),
                            ("Album tint", "album"),
                            ("No background", "bare"),
                        ],
                        "default",
                    ),
                    sw(
                        "bar_light_follow",
                        "Light pills follow light or dark mode",
                        "",
                        false,
                    ),
                ],
            ),
            sec(
                "Layout",
                &[
                    ch(
                        "bar_spacing",
                        "Top spacing",
                        "How far below the top edge maximised windows start",
                        &[("Flush", "flush"), ("Small gap", "gap"), ("Tight", "tight")],
                        "flush",
                    ),
                    ch(
                        "bar_size",
                        "Bar height",
                        "",
                        &[("32 px", "regular"), ("Compact", "compact")],
                        "regular",
                    ),
                    ch(
                        "bar_maximised",
                        "When an app is maximised",
                        "",
                        &[("Stay islands", "stay"), ("Melt into a bar", "melt")],
                        "stay",
                    ),
                    ch(
                        "bar_fullscreen",
                        "Full-screen video and games",
                        "Over full-screen video the time stays as a small pill; games always hide the bar",
                        &[("Clock pill", "pill"), ("Hide", "hide")],
                        "pill",
                    ),
                    ch(
                        "bar_colour",
                        "Colour",
                        "",
                        &[
                            ("Dark", "dark"),
                            ("Glass", "glass"),
                            ("Wallpaper", "wallpaper"),
                        ],
                        "dark",
                    ),
                    ch(
                        "bar_status",
                        "Status icons",
                        "Separate: each icon opens its own menu",
                        &[("One button", "one"), ("Separate", "separate")],
                        "one",
                    ),
                    ch(
                        "bar_left",
                        "Left island",
                        "",
                        &[("Name and menus", "menus"), ("Name only", "name")],
                        "menus",
                    ),
                    sw(
                        "app_menus",
                        "App menus",
                        "File, Edit, View of the app in front",
                        true,
                    ),
                    ch(
                        "bar_tray",
                        "Tray icons",
                        "",
                        &[("On hover", "hover"), ("Always", "always"), ("Off", "off")],
                        "hover",
                    ),
                ],
            ),
            sec(
                "Clock",
                &[
                    ch("bar_weekday", "Weekday", "", SHORT_LONG, "short"),
                    sw("bar_day", "Day of the month", "", true),
                    ch("bar_month", "Month", "", SHORT_LONG, "short"),
                    sw("bar_year", "Year", "", false),
                    sw("bar_24h", "24-hour clock", "", false),
                    sw("bar_ampm", "Show AM/PM", "With the 12-hour clock", false),
                    sw("clock_seconds", "Show seconds", "", false),
                    ch(
                        "bar_date_first",
                        "Date",
                        "",
                        &[("Before the time", "1"), ("After the time", "0")],
                        "1",
                    ),
                ],
            ),
            sec(
                "Battery",
                &[
                    ch(
                        "bar_battery_style",
                        "Battery icon",
                        "",
                        &[
                            ("5 bars", "segments"),
                            ("Outline", "outline"),
                            ("Solid", "solid"),
                            ("Slim", "slim"),
                        ],
                        "segments",
                    ),
                    sw(
                        "bar_battery_low",
                        "Level colours",
                        "Green, then orange at 40% and red at 20%",
                        true,
                    ),
                    ch(
                        "bar_charge_anim",
                        "Charging",
                        "",
                        &[("Pulse", "pulse"), ("Shimmer", "shimmer"), ("None", "none")],
                        "pulse",
                    ),
                    ch(
                        "bar_battery_text",
                        "Percentage",
                        "",
                        &[("Shown", "both"), ("When low", "low"), ("Off", "icon")],
                        "icon",
                    ),
                    ch(
                        "bar_battery_pct_at",
                        "Percentage place",
                        "",
                        &[("Beside", "beside"), ("Inside", "inside")],
                        "beside",
                    ),
                ],
            ),
            sec(
                "Icon Styles",
                &[
                    ch(
                        "bar_icon_wifi",
                        "Wi-Fi",
                        "",
                        &[("Fan", "fan"), ("Bars", "bars")],
                        "fan",
                    ),
                    ch(
                        "bar_icon_bt",
                        "Bluetooth",
                        "",
                        &[("Line", "line"), ("Badge", "badge")],
                        "line",
                    ),
                    ch(
                        "bar_icon_sound",
                        "Sound",
                        "",
                        &[("Waves", "waves"), ("Bars", "bars")],
                        "waves",
                    ),
                    ch(
                        "bar_app_icon",
                        "App icon",
                        "",
                        &[
                            ("One colour", "mono"),
                            ("Full colour", "colour"),
                            ("Off", "off"),
                        ],
                        "mono",
                    ),
                ],
            ),
            sec(
                "Shown in the Bar",
                &[
                    sw(
                        "bar_logo",
                        "Glass logo",
                        "Sleep, restart and shut down",
                        false,
                    ),
                    sw("bar_search", "Spotlight search", "", false),
                    sw("privacy_dots", "Mic and camera dots", "", true),
                    sw("bar_sound", "Sound", "", true),
                    sw("bar_battery", "Battery", "", true),
                    sw("bar_bt", "Bluetooth", "", true),
                    sw("bar_wifi", "Wi-Fi", "", true),
                    sw("bar_song", "Now playing", "", true),
                    sw(
                        "bar_detail",
                        "Song details",
                        "Artist beside the title",
                        false,
                    ),
                ],
            ),
        ],
    },
    Page {
        name: "Dock",
        glyph: '\u{eca5}',
        color: 0xff5e5ce6,
        group: false,
        words: "size magnification position left right bottom taskbar trash downloads stacks",
        sections: &[
            sec(
                "",
                &[
                    slider("dock_size", "Size", "", (36, 72, 48), "px"),
                    sw(
                        "magnify",
                        "Magnification",
                        "Icons grow under the pointer",
                        true,
                    ),
                    ch(
                        "dock_position",
                        "Position on screen",
                        "",
                        &[("Left", "left"), ("Bottom", "bottom"), ("Right", "right")],
                        "bottom",
                    ),
                    sw("minimize_fx", "Minimise windows into the Dock", "", true),
                    sw(
                        "hide_taskbar",
                        "Hide the Windows taskbar",
                        "While the Dock and the menu bar are both on",
                        true,
                    ),
                    ch(
                        "stack_sort",
                        "Sort stacks by",
                        "",
                        &[("Date added", "date"), ("Name", "name")],
                        "date",
                    ),
                ],
            ),
            sec(
                "Show in Dock",
                &[
                    sw("dock_fixed_apps", "Apps", "", true),
                    sw("dock_fixed_mission", "Mission Control", "", true),
                    sw("dock_fixed_games", "Games", "", true),
                    sw("dock_fixed_downloads", "Downloads", "", true),
                    sw("dock_fixed_control", "Control Center", "", true),
                    sw("dock_fixed_trash", "Trash", "", true),
                ],
            ),
        ],
    },
    Page {
        name: "Control Center",
        glyph: '\u{e9e9}',
        color: 0xff8e8e93,
        group: false,
        words: "tiles toggles layout calendar week controls",
        sections: &[sec(
            "",
            &[
                sw(
                    "live_controls",
                    "Change settings from Control Center",
                    "Wi-Fi, Bluetooth, sound and brightness. Off: the panel only shows them",
                    // On, as the shell reads a missing live_controls (bar/src/panels.rs `live_in`).
                    true,
                ),
                sw("cal_week", "Calendar shows the week", "", false),
                button(
                    "cc_layout",
                    "Tile layout",
                    "Arrange tiles in Control Center with Edit",
                    "Reset",
                ),
            ],
        )],
    },
    Page {
        name: "Island and Live Activities",
        glyph: '\u{e916}',
        color: 0xffff9f0a,
        group: false,
        words: "now bar island glow tint music lyrics timer activities",
        sections: &[
            sec(
                "Look",
                &[
                    ch(
                        "live_style",
                        "Activity style",
                        "Every activity but music: a ring, a glow and a tint in its colour",
                        &[
                            ("Glow + tint", "glow_tint"),
                            ("Glow", "glow"),
                            ("Tint", "tint"),
                            ("Plain", "plain"),
                        ],
                        "glow_tint",
                    ),
                    slider(
                        "live_glow",
                        "Glow",
                        "How far the glow reaches",
                        (0, 28, 14),
                        "px",
                    ),
                    slider(
                        "live_tint",
                        "Tint",
                        "How much colour is in the island",
                        (0, 45, 20),
                        "%",
                    ),
                    ch(
                        "bar_idle",
                        "Middle island when idle",
                        "",
                        &[("Hide", "hide"), ("Date", "date"), ("Weather", "weather")],
                        "hide",
                    ),
                ],
            ),
            sec(
                "Music",
                &[
                    ch(
                        "island_song_icon",
                        "Song icon",
                        "",
                        &[("Cover", "cover"), ("Equaliser", "eq"), ("Note", "note")],
                        "cover",
                    ),
                    ch(
                        "island_song_colour",
                        "Song colour",
                        "",
                        &[("Album tint", "album"), ("Charcoal", "charcoal")],
                        "album",
                    ),
                    ch(
                        "island_song_details",
                        "Song details",
                        "Full: the round cover, the artist and a progress line",
                        &[("Simple", "simple"), ("Full", "full")],
                        "simple",
                    ),
                    sw("lyrics", "Lyrics", "Synced lyrics in the music card", true),
                    Row {
                        key: glass_sys::spotify::auth::CLIENT_TARGET,
                        title: "Spotify client ID",
                        caption: "Connect in the playerÃ¢â‚¬â„¢s Queue",
                        ctl: Ctl::Secret,
                    },
                ],
            ),
            sec(
                "Activities",
                &[
                    sw("live_music", "Music", "", true),
                    sw("live_call", "Calls", "", true),
                    sw("live_recording", "Screen recording", "", true),
                    sw(
                        "live_friday",
                        "FRIDAY",
                        "Listening, thinking, speaking",
                        true,
                    ),
                    ch(
                        "friday_look",
                        "FRIDAY look",
                        "Her mood ring in the island, or a bubble beside music",
                        &[("Mood ring", "ring"), ("Split bubble", "split")],
                        "ring",
                    ),
                    ch(
                        "friday_listen",
                        "FRIDAY listening",
                        "Always with the ring pulse",
                        &[
                            ("Bars + words", "bars,words"),
                            ("Voice bars", "bars"),
                            ("Live words", "words"),
                            ("Ring only", "ring"),
                        ],
                        "bars,words",
                    ),
                    ch(
                        "friday_think",
                        "FRIDAY thinking",
                        "",
                        &[
                            ("All three", "shimmer,orbit,sweep"),
                            ("Shimmer text", "shimmer"),
                            ("Orbit dot", "orbit"),
                            ("Colour sweep", "sweep"),
                        ],
                        "shimmer,orbit,sweep",
                    ),
                    ch(
                        "friday_speak_look",
                        "FRIDAY speaking",
                        "",
                        &[("Voice wave", "wave"), ("Bars", "bars")],
                        "wave",
                    ),
                    ch(
                        "friday_down",
                        "When FRIDAY can't help",
                        "Offline, mic blocked or no model",
                        &[("Grey ring and reason", "grey"), ("Amber dot", "dot")],
                        "grey",
                    ),
                    ch(
                        "friday_answer",
                        "FRIDAY answer",
                        "Click her island to see the reply and results",
                        &[("Island grows", "grow"), ("Card below", "below")],
                        "grow",
                    ),
                    ch(
                        "friday_ask",
                        "Before FRIDAY sends",
                        "Asks before a request leaves this PC",
                        &[("In the island", "island"), ("Card with preview", "card")],
                        "island",
                    ),
                    sw("live_privacy", "Mic and camera", "", true),
                    sw("live_timer", "Timers", "", true),
                    sw("live_stopwatch", "Stopwatch", "", true),
                    sw("live_download", "Downloads", "", true),
                    sw("live_copy", "File copies", "", true),
                    sw("live_charging", "Charging", "", true),
                    sw("live_battery", "Low battery", "", true),
                    sw("live_calendar", "Next meeting", "", true),
                    sw("live_bluetooth", "Bluetooth device connected", "", true),
                    sw("live_earbuds", "Earbuds battery", "", true),
                    sw("live_focus", "Focus on and off", "", true),
                    sw("live_game", "Game mode", "", true),
                    sw("live_copied", "Copied to clipboard", "", true),
                    sw("live_shelf", "File shelf", "", true),
                    sw("live_rain", "Rain coming", "", true),
                    sw("live_vpn", "VPN", "", true),
                    sw("live_hotspot", "Hotspot", "", true),
                ],
            ),
        ],
    },
    Page {
        name: "Notifications",
        glyph: '\u{ea8f}',
        color: 0xffff3b30,
        group: false,
        words: "banners do not disturb dnd focus preview alerts",
        sections: &[sec(
            "",
            &[
                sw(
                    "dnd",
                    "Do Not Disturb",
                    "No banners; notifications wait in Notification Center",
                    false,
                ),
                ch(
                    "banner_secs",
                    "Banners stay for",
                    "",
                    &[("4 s", "4"), ("6 s", "6"), ("10 s", "10")],
                    "6",
                ),
                ch(
                    "notify_preview",
                    "Show previews",
                    "Never: only the app's name until you open it",
                    &[("Always", "always"), ("Never", "never")],
                    "always",
                ),
            ],
        )],
    },
    Page {
        name: "Focus",
        glyph: '\u{e708}',
        color: 0xff5856d6,
        group: false,
        words: "focus do not disturb dnd work gaming sleep schedule quiet",
        sections: &[
            sec(
                "",
                &[ch(
                    "focus",
                    "Focus",
                    "Banners wait in Notification Center",
                    FOCUS,
                    "",
                )],
            ),
            sec(
                "Schedules",
                &[
                    ch("focus_sched_work", "Work", "", WORK, "0|1111100|540|1020"),
                    ch(
                        "focus_sched_sleep",
                        "Sleep",
                        "",
                        SLEEP,
                        "0|1111111|1380|420",
                    ),
                    ch(
                        "focus_sched_dnd",
                        "Do Not Disturb",
                        "",
                        DND,
                        "0|1111111|1320|420",
                    ),
                    sw(
                        "focus_sched_gaming",
                        "Focus while gaming",
                        "Banners wait while a game is in front",
                        true,
                    ),
                ],
            ),
        ],
    },
    Page {
        name: "Calendar",
        glyph: '\u{e787}',
        color: 0xffff9500,
        group: false,
        words: "calendar google ics meetings agenda events",
        sections: &[sec(
            "Your next meeting shows in the island and Notification Center",
            &[
                info("calendar_links", "Google Calendar", ""),
                Row {
                    key: crate::facts::CALENDAR,
                    title: "Add a calendar",
                    caption: "Paste its secret address in iCal format (https://\u{2026}.ics); Enter adds it. Kept in Windows Credential Manager",
                    ctl: Ctl::Secret,
                },
                button("calendar_clear", "Remove all calendars", "", "Remove"),
            ],
        )],
    },
    Page {
        name: "Desktop and Widgets",
        glyph: '\u{f0e2}',
        color: 0xff30b0c7,
        group: false,
        words: "widgets wallpaper desktop menu screen time stacks dim",
        sections: &[
            sec(
                "",
                &[
                    sw(
                        "dim_widgets",
                        "Dim widgets",
                        "Widgets fade while an app is in front",
                        false,
                    ),
                    sw(
                        "wallpaper_click",
                        "Click wallpaper to show the desktop",
                        "Windows move aside, as on a Mac",
                        true,
                    ),
                    sw(
                        "desktop_menu",
                        "Glass desktop menu",
                        "Shift and right-click opens Windows' own menu",
                        true,
                    ),
                    sw(
                        "screen_time",
                        "Screen time",
                        "Counts time per app for the Screen Time widget",
                        true,
                    ),
                    sw("stacks_shortcuts", "Shortcuts in desktop stacks", "", false),
                ],
            ),
            sec(
                "Velvet wallpaper",
                &[
                    sw(
                        "velvet_wallpaper",
                        "Velvet in Glass",
                        "Use Glass to animate your desktop",
                        false,
                    ),
                    button(
                        "velvet_preview",
                        "Preview in Wallpaper Engine",
                        "Try your waves in a separate window",
                        "Preview",
                    ),
                    button(
                        "velvet_apply",
                        "Use Wallpaper Engine",
                        "Replace your wallpaper and stop native waves",
                        "Apply",
                    ),
                    slider(
                        "velvet_motion",
                        "Wave motion",
                        "Set to 0 for still waves",
                        (0, 100, 42),
                        "%",
                    ),
                    ch(
                        "velvet_battery",
                        "On battery",
                        "Gentle pauses at OLED idle or in Energy Saver",
                        &[
                            ("Still", "still"),
                            ("Gentle", "gentle"),
                            ("Normal", "normal"),
                        ],
                        "gentle",
                    ),
                    sw(
                        "velvet_theme",
                        "Match Windows theme",
                        "Light by day and dark at night while Velvet is on",
                        true,
                    ),
                    sw(
                        "velvet_accent",
                        "Match Windows accent",
                        "Use Velvet colours for the Windows accent",
                        false,
                    ),
                ],
            ),
        ],
    },
    Page {
        name: "Spotlight",
        glyph: '\u{e721}',
        color: 0xff8e8e93,
        group: true,
        words: "search web currency friday",
        sections: &[sec(
            "",
            &[
                sw(
                    "spotlight_web",
                    "Web results",
                    "\"Search the web\" at the end of the results",
                    true,
                ),
                sw("spotlight_rates", "Currency conversion", "", true),
                sw("spotlight_friday", "Ask FRIDAY", "", true),
            ],
        )],
    },
    Page {
        name: "Games",
        glyph: '\u{e7fc}',
        color: 0xff34c759,
        group: false,
        words: "games steam epic covers sort hidden",
        sections: &[sec(
            "",
            &[
                ch(
                    "games_sort",
                    "Sort games by",
                    "",
                    &[
                        ("Recent", "recent"),
                        ("Name", "name"),
                        ("Play time", "played"),
                    ],
                    "recent",
                ),
                sw("games_showhidden", "Show hidden games", "", false),
                info(
                    "games_window",
                    "Covers and launch options",
                    "In the Games window",
                ),
            ],
        )],
    },
    Page {
        name: "Keyboard Shortcuts",
        glyph: '\u{e765}',
        color: 0xff8e8e93,
        group: false,
        words: "keys hotkeys shortcuts keyboard",
        sections: &[sec(
            "",
            &[
                sw("key_spotlight", "Spotlight", "Alt+Space", true),
                sw("key_apps", "Apps", "Alt+F1", true),
                sw("key_mission", "Mission Control", "Ctrl+Up", true),
                sw("key_shot", "Screenshot", "Ctrl+Shift+5", true),
                sw("key_forcequit", "Force quit", "Ctrl+Alt+Esc", true),
                sw("key_friday", "FRIDAY", "F13", true),
            ],
        )],
    },
    Page {
        name: "Hot Corners",
        glyph: '\u{e740}',
        color: 0xff64d2ff,
        group: false,
        words: "corners mouse pointer edge",
        sections: &[sec(
            "Hold the pointer in a corner",
            &[
                ch("corner_tl", "Top left", "", CORNER, "off"),
                ch("corner_tr", "Top right", "", CORNER, "desktop"),
                ch("corner_bl", "Bottom left", "", CORNER, "off"),
                ch("corner_br", "Bottom right", "", CORNER, "off"),
            ],
        )],
    },
    Page {
        name: "Screenshots",
        glyph: '\u{e722}',
        color: 0xffff9500,
        group: false,
        words: "screenshot capture f6 sharex thumbnail timer",
        sections: &[sec(
            "",
            &[
                sw("key_f6", "F6 takes a screenshot", "In every app", true),
                sw(
                    "screenshot_thumb",
                    "Show thumbnail",
                    "A small preview you can drag into apps",
                    true,
                ),
                ch(
                    "shot_mode",
                    "Ctrl+Shift+5 captures",
                    "",
                    &[("Area", "Area"), ("Window", "Window"), ("Screen", "Screen")],
                    "Area",
                ),
                ch(
                    "shot_timer",
                    "Timer",
                    "Before Ctrl+Shift+5 captures",
                    &[("None", "0"), ("3 s", "3"), ("5 s", "5"), ("10 s", "10")],
                    "0",
                ),
            ],
        )],
    },
    Page {
        name: "Battery and Power",
        glyph: '\u{e945}',
        color: 0xff34c759,
        group: false,
        words: "battery power keep awake sleep screen plugged",
        sections: &[
            sec(
                "",
                &[ch(
                    "keep_awake",
                    "Keep awake",
                    "Prevent sleep and keep the display on.",
                    &[
                        ("Off", "off"),
                        ("1 hour", "hour"),
                        ("While plugged in", "plugged"),
                        ("Always", "always"),
                    ],
                    "off",
                )],
            ),
            sec(
                "On battery",
                &[
                    sw(
                        "anim_battery_simple",
                        "Simplify motion on battery",
                        "Pause loops and shorten transitions.",
                        true,
                    ),
                    sw(
                        "appearance_battery",
                        "Auto appearance on battery",
                        "When off, Auto stays dark to save power.",
                        false,
                    ),
                ],
            ),
            sec(
                "Graphics memory",
                &[
                    sw(
                        "gfx_free_game",
                        "Free graphics memory for games",
                        "Release unused panels when a game starts.",
                        true,
                    ),
                    button(
                        "release_panels",
                        "Release closed panels",
                        "Apps, Spotlight and Mission Control stay available.",
                        "Free now",
                    ),
                ],
            ),
        ],
    },
    Page {
        name: "About",
        glyph: '\u{e946}',
        color: 0xff8e8e93,
        group: true,
        words: "version folder files log errors update restart quit",
        sections: &[
            sec(
                "",
                &[
                    info("about_glass", "Glass", "A macOS-style desktop for Windows"),
                    info("about_build", "Version", ""),
                    button(
                        "open_folder",
                        "Settings folder",
                        r"%LOCALAPPDATA%\GlassV2\Settings",
                        "Open",
                    ),
                ],
            ),
            sec(
                "Error log",
                &[
                    info("about_log", "Error log", ""),
                    button(
                        "open_log",
                        "Open the error log",
                        r"%LOCALAPPDATA%\GlassV2\Logs\v2-errors.txt",
                        "Open",
                    ),
                    button("clear_log", "Clear the error log", "", "Clear"),
                ],
            ),
            sec(
                "Administrator actions",
                &[
                    info("admin_status", "ModePicker helper", ""),
                    button(
                        "admin_probe",
                        "Check helper",
                        "Windows can ask for approval when offline",
                        "Check",
                    ),
                    button(
                        "admin_dns",
                        "Flush DNS",
                        "Clear cached network addresses",
                        "ReviewÃ¢â‚¬Â¦",
                    ),
                    button(
                        "admin_audio",
                        "Restart Windows Audio",
                        "Interrupts active calls and playback",
                        "ReviewÃ¢â‚¬Â¦",
                    ),
                    button(
                        "admin_temp",
                        "Clean Windows Temp",
                        "Old temporary files only Ã‚Â· permanent",
                        "ReviewÃ¢â‚¬Â¦",
                    ),
                ],
            ),
            sec(
                "Updates",
                &[
                    info(
                        "about_memory",
                        "Resident memory",
                        "Glass and HUD together Ã‚Â· active goal 150 MB",
                    ),
                    info("about_pair", "Current files", "Glass and ModePicker"),
                    info(
                        "about_previous",
                        "Rollback files",
                        "File presence only Ã‚Â· recovery requires confirmation",
                    ),
                    info(
                        "about_check",
                        "Integrity",
                        "Compare both x64 pairs with their saved SHA-256 hashes",
                    ),
                    button(
                        "verify_pair",
                        "Verify recovery",
                        "Read only. Both apps keep running.",
                        "Verify",
                    ),
                    button(
                        "rollback_pair",
                        "Restore previous build",
                        "Requires a successful check and Windows confirmation",
                        "RestoreÃ¢â‚¬Â¦",
                    ),
                    info("about_update", "Update", ""),
                    button(
                        "install_update",
                        "Install a waiting update",
                        "Windows asks for admin; Glass V2 restarts. The old version is kept for one-step rollback",
                        "Install now",
                    ),
                ],
            ),
            sec(
                "",
                &[
                    button(
                        "restart_glass",
                        "Restart Glass",
                        "Open apps stay open; Glass is back in a few seconds",
                        "Restart",
                    ),
                    button(
                        "quit_glass",
                        "Quit Glass",
                        "Windows' own taskbar and banners come back",
                        "Quit",
                    ),
                ],
            ),
        ],
    },
];
/// The built-in pages, with any extra pages (extra.rs) before About.
pub fn pages() -> &'static [Page] {
    static ALL: std::sync::OnceLock<Vec<Page>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let (about, rest) = BUILT_IN.split_last().expect("About");
        let mut all = rest.to_vec();
        all.extend(crate::extra::load());
        all.push(*about);
        all
    })
}
#[cfg(test)]
fn extra_key(key: &str) -> bool {
    let n = pages().len() - BUILT_IN.len();
    pages()[BUILT_IN.len() - 1..][..n]
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .any(|r| r.key == key)
}
/// Hit for search: page, section and row indices; `section == PAGE` is the page itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Found {
    pub page: usize,
    pub section: usize,
    pub row: usize,
}
pub const PAGE: usize = usize::MAX;
/// Every word must match. Ranks: pages whose name starts with the first word, then that page's
/// rows, then row titles starting with it, then titles containing it, then captions, options, keywords.
pub fn search(query: &str) -> Vec<Found> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let Some(first) = words.first().map(String::as_str) else {
        return vec![];
    };
    let starts = |text: &str| text.split_whitespace().any(|t| t.starts_with(first));
    let mut out = vec![];
    for (p, page) in pages().iter().enumerate() {
        let name = page.name.to_lowercase();
        let page_hit = starts(&name);
        let about = format!("{name} {}", page.words).to_lowercase();
        if words.iter().all(|w| about.contains(w.as_str())) {
            let found = Found {
                page: p,
                section: PAGE,
                row: 0,
            };
            out.push((if page_hit { 0 } else { 4 }, found));
        }
        for (s, section) in page.sections.iter().enumerate() {
            for (r, row) in section.rows.iter().enumerate() {
                let title = row.title.to_lowercase();
                let rest = format!(
                    "{} {} {} {}",
                    row.caption, section.header, page.name, row.key
                )
                .to_lowercase()
                .replace('_', " ");
                let options = match row.ctl {
                    Ctl::Choice(o, _) => o.iter().map(|o| o.0).collect::<Vec<_>>().join(" "),
                    Ctl::Colours => COLOURS.iter().map(|o| o.0).collect::<Vec<_>>().join(" "),
                    _ => String::new(),
                }
                .to_lowercase();
                if !words.iter().all(|w| {
                    title.contains(w.as_str())
                        || rest.contains(w.as_str())
                        || options.contains(w.as_str())
                }) {
                    continue;
                }
                let rank = if page_hit {
                    1
                } else if starts(&title) {
                    2
                } else if title.contains(first) {
                    3
                } else {
                    4
                };
                out.push((
                    rank,
                    Found {
                        page: p,
                        section: s,
                        row: r,
                    },
                ));
            }
        }
    }
    // Stable: equal ranks keep catalogue order, each page before its rows.
    out.sort_by_key(|v| v.0);
    out.into_iter().map(|v| v.1).take(40).collect()
}
pub fn row(f: Found) -> &'static Row {
    &pages()[f.page].sections[f.section].rows[f.row]
}
pub fn title(f: Found) -> &'static str {
    if f.section == PAGE {
        pages()[f.page].name
    } else {
        row(f).title
    }
}
/// Keys the window may import from V1 (read-only) into its own V2 file.
/// Older spellings the bar still honours are imported too; `live_controls` never is.
pub fn known(key: &str) -> bool {
    const LEGACY: [&str; 6] = [
        "bar_cc",
        "islands",
        "bar_clock",
        "bar_island_look",
        "clock_date",
        "battery_pct",
    ];
    let ours = pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .any(|r| r.key == key && !matches!(r.ctl, Ctl::Button(_) | Ctl::Secret));
    key != "live_controls"
        && (ours
            || LEGACY.contains(&key)
            || key.starts_with("anim_")
                && key.len() < 64
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}
/// Controls no V2 part reads: never shown (test `no_placeholder_rows`).
/// `solid_glass` is read by this window itself; extra pages' keys by the program that ships them.
#[cfg(test)]
pub fn soon(key: &str) -> bool {
    let status = crate::store::status(key);
    key != "solid_glass"
        && (status.starts_with("coming") || status.starts_with("not read"))
        && !extra_key(key)
}
#[test]
fn spotify_key_is_searchable_but_never_a_settings_value() {
    let key = glass_sys::spotify::auth::CLIENT_TARGET;
    assert!(!known(key));
    assert!(
        search("Spotify")
            .into_iter()
            .any(|f| f.section != PAGE && row(f).key == key && matches!(row(f).ctl, Ctl::Secret))
    );
}

#[test]
fn search_matching() {
    let titles = |q: &str| search(q).into_iter().map(title).collect::<Vec<_>>();
    // The Dock page, then its rows, before rows elsewhere that mention the Dock.
    let dock = search("dock");
    let first_other = dock.iter().position(|f| pages()[f.page].name != "Dock");
    let last_dock = dock.iter().rposition(|f| pages()[f.page].name == "Dock");
    assert_eq!(
        (dock[0].section, pages()[dock[0].page].name),
        (PAGE, "Dock")
    );
    assert!(last_dock < first_other && first_other.is_some());
    // Title prefix ranks first; every word must match somewhere.
    assert_eq!(titles("magn")[0], "Magnification");
    assert!(titles("dock magn").contains(&"Magnification"));
    // Options, captions and keywords are searchable; case and spacing are ignored.
    assert!(titles("  SHIMMER ").contains(&"Charging"));
    assert!(titles("ruby").contains(&"Glass colour"));
    assert!(titles("frosted").contains(&"Glass"));
    assert!(titles("24-hour").contains(&"24-hour clock"));
    assert!(titles("zzz-none").is_empty() && titles("   ").is_empty());
    assert!(
        known("bar_island_look")
            && known("anim_trash_speed")
            && known("bar_clock")
            && !known("open_folder")
            && !known("x")
            && !known("live_controls")
    );
}
#[test]
fn parity_pages_keep_live_rows() {
    for (page, keys) in [
        ("Appearance", &["appearance"][..]),
        (
            "Battery and Power",
            &[
                "keep_awake",
                "anim_battery_simple",
                "gfx_free_game",
                "appearance_battery",
                "release_panels",
            ][..],
        ),
        (
            "Focus",
            &[
                "focus",
                "focus_sched_work",
                "focus_sched_sleep",
                "focus_sched_gaming",
                "focus_sched_dnd",
            ][..],
        ),
        (
            "Calendar",
            &["calendar_links", crate::facts::CALENDAR, "calendar_clear"][..],
        ),
        (
            "About",
            &[
                "about_build",
                "open_folder",
                "open_log",
                "clear_log",
                "restart_glass",
                "quit_glass",
            ][..],
        ),
    ] {
        let p = pages()
            .iter()
            .find(|p| p.name == page)
            .expect("built-in page");
        for &key in keys {
            assert!(
                p.sections.iter().flat_map(|s| s.rows).any(|r| r.key == key),
                "{page} missing {key}"
            );
        }
    }
}

#[test]
fn velvet_opt_in_and_oled_defaults() {
    let get = |key: &str| {
        &pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .find(|r| r.key == key)
            .expect("display setting")
            .ctl
    };
    assert_eq!(get("oled_protection"), &Ctl::Switch(true));
    assert_eq!(get("velvet_wallpaper"), &Ctl::Switch(false));
    assert_eq!(get("velvet_preview"), &Ctl::Button("Preview"));
    assert_eq!(get("velvet_apply"), &Ctl::Button("Apply"));
    assert_eq!(get("velvet_theme"), &Ctl::Switch(true));
    assert_eq!(get("velvet_accent"), &Ctl::Switch(false));
    assert!(matches!(
        get("velvet_motion"),
        Ctl::Slider {
            min: 0,
            max: 100,
            def: 42,
            ..
        }
    ));
    assert!(matches!(get("velvet_battery"), Ctl::Choice(_, "gentle")));
}

#[test]
fn lens_sample_defaults_off() {
    assert!(
        pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .any(|row| row.key == "glass_lens_sample"
                && matches!(row.ctl, Ctl::Switch(false))
                && !soon(row.key))
    );
}
/// Every row shown must work: no control may be one that no V2 part reads.
#[test]
fn no_placeholder_rows() {
    for p in pages() {
        for r in p.sections.iter().flat_map(|s| s.rows) {
            assert!(
                !soon(r.key) || matches!(r.ctl, Ctl::Button(_) | Ctl::Info(_)),
                "{} / {}: {}",
                p.name,
                r.title,
                crate::store::status(r.key)
            );
        }
    }
}
