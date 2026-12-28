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
    /// An animation: its switch (the row key) and a speed stored under this second key.
    Anim(&'static str),
    /// A row in a list the owner reorders: the setting holding the order (comma ids), and the
    /// default of the row's own switch when it has one.
    Ordered {
        list: &'static str,
        switch: Option<bool>,
    },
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
/// An animation whose motion reads `<id>_speed` (test `speed_rows_reach_a_reader`).
macro_rules! speed {
    ($id:literal, $title:expr, $caption:expr $(,)?) => {
        Row {
            key: $id,
            title: $title,
            caption: $caption,
            ctl: Ctl::Anim(concat!($id, "_speed")),
        }
    };
}
/// The segments of an animation's speed (V1 Settings).
pub const SPEEDS: [(&str, &str); 3] = [("Slower", "0.75"), ("Normal", "1"), ("Faster", "1.35")];
const fn priority(key: &'static str, title: &'static str) -> Row {
    Row {
        key,
        title,
        caption: "",
        ctl: Ctl::Ordered {
            list: "live_order",
            switch: None,
        },
    }
}
const fn source(key: &'static str, title: &'static str, caption: &'static str) -> Row {
    Row {
        key,
        title,
        caption,
        ctl: Ctl::Ordered {
            list: "lyrics_order",
            switch: Some(true),
        },
    }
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
/// The moving wallpaper's picture (desktop-extras velvet.rs), chosen on picture tiles.
pub const SCENE: &str = "wall_scene";
/// One step of the first-run setup: it stands on its own page, so that page's picture shows
/// each choice as it is made.
pub struct Step {
    pub page: &'static str,
    /// The page's row the step asks about; "" is the power plans, kept by ModePicker.
    pub key: &'static str,
    pub title: &'static str,
    pub text: &'static str,
}
pub const SETUP: [Step; 4] = [
    Step {
        page: "Appearance",
        key: "glass_colour",
        title: "Pick a glass colour",
        text: "Menus, the Dock and panels take it on.",
    },
    Step {
        page: "Dock",
        key: "dock_position",
        title: "Where should the Dock be?",
        text: "Your apps, one click away.",
    },
    Step {
        page: "Menu Bar",
        key: "bar_style",
        title: "Pick a menu bar style",
        text: "Small islands, or one bar across the top.",
    },
    Step {
        page: "Battery and Power",
        key: "",
        title: "Set your power plans",
        text: "ModePicker keeps one plan for plugged in and one for battery.",
    },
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
                    ch(
                        "keyboard_light",
                        "Keyboard light",
                        "G-Helper restores its own level on plug and wake",
                        &[("Off", "0"), ("Low", "1"), ("Med", "2"), ("High", "3")],
                        "0",
                    ),
                    sw(
                        "glass_sounds",
                        "Glass sounds",
                        "Soft sounds for a timer, a download, a dropped file, switches and errors. Quiet in games and calls",
                        true,
                    ),
                    sw(
                        "volume_click",
                        "Volume click",
                        "A soft click when the volume changes",
                        false,
                    ),
                    sw(
                        "mute_nudge",
                        "Tell me when I talk while muted",
                        "When you mute in the call itself, not with the mic key. Only loudness is read",
                        true,
                    ),
                    sw(
                        "whats_new",
                        "What's New after updates",
                        "A short card the first time a new build starts",
                        true,
                    ),
                ],
            ),
            sec(
                "Files",
                &[
                    sw(
                        "file_tools",
                        "File tools",
                        "Smaller, convert, zip and more, from the shelf, desktop stacks and Spotlight",
                        true,
                    ),
                    sw(
                        "lift_subject",
                        "Lift subjects",
                        "Hold on a picture in Quick Look. Needs File tools",
                        true,
                    ),
                ],
            ),
            sec(
                "Weather",
                &[
                    info("weather_city", "Weather city", ""),
                    Row {
                        key: "weather_search",
                        title: "Change city",
                        caption: "Type a city, then Enter",
                        ctl: Ctl::Text(""),
                    },
                ],
            ),
        ],
    },
    Page {
        name: "Appearance",
        glyph: '\u{e790}',
        color: 0xff0a84ff,
        group: false,
        words: "dark light theme glass colour color tint material frosted liquid refraction transparency",
        sections: &[
            sec(
                "",
                &[
                    ch(
                        "appearance",
                        "Appearance",
                        "Windows' look. Auto: light from sunrise to sunset. Glass follows what is behind it",
                        &[("Light", "light"), ("Dark", "dark"), ("Auto", "auto")],
                        "dark",
                    ),
                    sw(
                        "oled_protection",
                        "OLED protection",
                        "Black bar, small shifts and soft highlights",
                        true,
                    ),
                    sw(
                        "oled_rest",
                        "Rest the bar, Dock and widgets",
                        "Dim when you are away. Fade when one window stays still for 10 minutes",
                        true,
                    ),
                    sw(
                        "flash_guard",
                        "Soften sudden white at night",
                        "From sunset to sunrise. Looks at the screen in memory only",
                        false,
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
                        crate::LIQUID,
                        "Liquid Glass",
                        "100: most liquid, bends what is behind it. 0: frosted",
                        (0, 100, 100),
                        "%",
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
                        "press_light",
                        "Light where you press",
                        "A soft light spreads through the glass from your click",
                        true,
                    ),
                    sw(
                        "saver_glass",
                        "Glass in Energy Saver",
                        "One still picture instead of live glass. Off: solid panels",
                        true,
                    ),
                    sw(
                        "solid_glass",
                        "Reduce transparency",
                        "Solid panels instead of see-through glass, everywhere",
                        false,
                    ),
                    sw(
                        "glass_fog",
                        "Fog on cold and rainy days",
                        "On Control Center and Notification Center. Wipe it off with the pointer. Reads the weather for your city",
                        true,
                    ),
                ],
            ),
            sec(
                "Icon Colours",
                &[
                    sw(
                        "icon_color",
                        "Colourful icons",
                        "Off: plain icons. App icons and warnings keep their colours",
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
                    speed!(
                        "anim_menus",
                        "Menus and dropdowns",
                        "Scale and fade from the top edge",
                    ),
                    speed!(
                        "anim_windows",
                        "Other windows",
                        "Settings, Games and prompts",
                    ),
                    anim(
                        "anim_sheet_back",
                        "Page behind a sheet",
                        "Games steps back a little",
                    ),
                    speed!(
                        "anim_settings_page",
                        "Settings page change",
                        "The highlight glides, the page slides in",
                    ),
                    anim(
                        "anim_glass_layers",
                        "Glass preview",
                        "The Appearance preview lifts apart",
                    ),
                    speed!("anim_switches", "Switches", "A stretchy knob"),
                    speed!(
                        "anim_checkbox",
                        "Checkboxes",
                        "A bounce while the tick draws",
                    ),
                    speed!("anim_buttons", "Button press", "A spring press"),
                    anim(
                        "anim_cover_tilt",
                        "Game covers",
                        "Covers turn toward your pointer",
                    ),
                    anim(
                        "anim_cover_flight",
                        "Game cover flight",
                        "The cover flies into the game's page",
                    ),
                    anim(
                        "anim_cover_wash",
                        "Game colour wash",
                        "The library takes a game's colour",
                    ),
                    anim(
                        "anim_about3d",
                        "3D laptop",
                        "Opens and turns in About This Laptop",
                    ),
                    sw(
                        "hold_to_shut_down",
                        "Little lid on Shut Down",
                        "A small laptop closes; let go early to stop",
                        true,
                    ),
                    speed!("anim_scroll", "Scrolling", "Momentum and soft edges"),
                    speed!(
                        "anim_glass_colour",
                        "Glass colour change",
                        "The glass crossfades to the new colour",
                    ),
                ],
            ),
            sec(
                "Menu Bar",
                &[
                    speed!("anim_press", "Island press", "A spring press"),
                    anim(
                        "anim_island",
                        "Island grows",
                        "A smooth morph, no overshoot",
                    ),
                    speed!(
                        "anim_live_bubbles",
                        "Activity bubbles",
                        "Drops stretch and snap apart",
                    ),
                    anim(
                        "anim_battery_charge",
                        "Battery while charging",
                        "A gentle pulse while it charges (live)",
                    ),
                    speed!(
                        "anim_volume",
                        "Volume change",
                        "The speaker's waves step in",
                    ),
                    speed!(
                        "anim_brightness",
                        "Brightness change",
                        "The sun's rays spin and grow",
                    ),
                    anim(
                        "anim_hud_keyboard",
                        "Keyboard light pill",
                        "Rises, and its keys light from the middle",
                    ),
                    anim(
                        "anim_hud_roll",
                        "Pill rolls between controls",
                        "Volume rolls away, brightness rolls in",
                    ),
                    speed!(
                        "anim_wifi_search",
                        "Wi-Fi searching",
                        "The arcs light in turn (live)",
                    ),
                    speed!("anim_bt_on", "Bluetooth turning on", "Pops in"),
                    speed!(
                        "anim_bt_search",
                        "Bluetooth connecting",
                        "Two rings ripple out (live)",
                    ),
                    speed!(
                        "anim_bt_connected",
                        "Bluetooth connected",
                        "Turns blue with a pop",
                    ),
                    anim(
                        "anim_battery_color",
                        "Battery colour",
                        "Crossfades green, orange and red",
                    ),
                    speed!(
                        "anim_power_mode",
                        "Power mode icon",
                        "Shrinks, turns and springs back",
                    ),
                    speed!(
                        "anim_cc_toggles",
                        "Control Center toggles",
                        "A spring press",
                    ),
                    anim(
                        "anim_cc_edit",
                        "Control Center editing",
                        "Tiles wobble while you arrange them",
                    ),
                    speed!(
                        "anim_clock",
                        "Clock minute change",
                        "Only the changed digits roll",
                    ),
                    anim(
                        "anim_privacy",
                        "Mic and camera in use",
                        "The dot breathes softly (live)",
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
                    anim(
                        "anim_friday_rings",
                        "Assistant rings",
                        "Thin rings turn while an assistant listens, thinks and speaks (live)",
                    ),
                    anim(
                        "anim_island_layers",
                        "Island opens in layers",
                        "Art, names and buttons arrive one after another",
                    ),
                    anim(
                        "anim_art_flip",
                        "Album art",
                        "The cover turns over when the song changes",
                    ),
                    anim(
                        "anim_island_moments",
                        "Island moments",
                        "Each island event moves in its own way",
                    ),
                ],
            ),
            sec(
                "Dock",
                &[
                    speed!("anim_layout", "Dock layout", "Icons glide to make room"),
                    anim(
                        "anim_dock_launch",
                        "App launch",
                        "A bounce until its window appears",
                    ),
                    anim(
                        "anim_dock_squash",
                        "Landing squash",
                        "Icons squash a little when they land",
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
                        "anim_minimize_dive",
                        "Minimise dive",
                        "The window dives into its Dock icon",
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
                        "anim_dock_progress",
                        "Download bar",
                        "Moves on the app's icon, then one hop",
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
                    speed!("anim_spotlight", "Spotlight", "Scales in with a fade"),
                    speed!(
                        "anim_apps_open",
                        "Apps grid opening",
                        "Icons grow in, row by row",
                    ),
                    speed!(
                        "anim_mission",
                        "Mission Control",
                        "Windows glide to the grid and back",
                    ),
                    speed!("anim_screenshot", "Screenshot", "A flash, then a thumbnail"),
                    speed!(
                        "anim_banner",
                        "Notification banner",
                        "Springs in from the edge",
                    ),
                    anim(
                        "anim_banner_stack",
                        "Waiting banners",
                        "The next one comes from behind",
                    ),
                    speed!(
                        "anim_nc_open",
                        "Notification Center",
                        "Slides in, rows follow",
                    ),
                    anim(
                        "anim_nc_stack",
                        "Notification stacks",
                        "An app's cards fan out from behind its front card",
                    ),
                    speed!("anim_nc_clear", "Clearing notifications", "Cards fold away"),
                    speed!("anim_widgets", "Widgets", "Month slides and today's glow"),
                    anim(
                        "anim_widgets_in",
                        "Widgets appearing",
                        "One after another, rising",
                    ),
                    anim(
                        "anim_weather",
                        "Weather",
                        "Clouds and rain move for a few seconds",
                    ),
                    anim(
                        "anim_widget_refresh",
                        "Widget refresh",
                        "The content dips as it updates",
                    ),
                    anim(
                        "anim_widget_flip",
                        "Widget flip",
                        "Turns over to show its options",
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
                        "Where maximised windows start. Float over can cover their Close button",
                        &[
                            ("Flush", "flush"),
                            ("Small gap", "gap"),
                            ("Tight", "tight"),
                            ("Float over", "float"),
                        ],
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
                        "Over full-screen video the time stays as a small pill; games hide the bar",
                        &[("Clock pill", "pill"), ("Hide", "hide")],
                        "pill",
                    ),
                    sw(
                        "bar_winkey",
                        "Show the menu bar when I press the Windows key in a game",
                        "To switch Wi-Fi or Bluetooth on or off. Not in exclusive full screen",
                        true,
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
                    Row {
                        key: "bar_app_glass",
                        title: "Glass per app",
                        caption: "Right-click an app\u{2019}s name in the menu bar to add it. To remove one, click, delete it from the text, press Enter",
                        ctl: Ctl::List(""),
                    },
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
                    sw(
                        "music_bars_sound",
                        "Music bars move with the sound",
                        "Off: the bars move whenever music plays, without listening to the sound",
                        true,
                    ),
                    sw(
                        "pause_on_headphones_out",
                        "Pause when headphones come out",
                        "The island offers Resume for a minute",
                        true,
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
                    sw(
                        "bar_scroll",
                        "Scroll to adjust",
                        "Wheel on the sound icon changes volume, on the battery icon brightness",
                        true,
                    ),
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
                        "dock_file_drop",
                        "Open files dropped on an app",
                        "An app that opens the file lights up",
                        true,
                    ),
                    sw(
                        "dock_sound_marks",
                        "Show which app makes sound",
                        "A small speaker on its icon, crossed when muted",
                        true,
                    ),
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
        words: "tiles toggles layout calendar week controls display hdr hz warmth",
        sections: &[sec(
            "",
            &[
                sw(
                    "live_controls",
                    "Change settings from Control Center",
                    "Wi-Fi, Bluetooth, sound, brightness, refresh rate, HDR, night light and scale. Off: the panel only shows them",
                    // On, as the shell reads a missing live_controls (bar/src/panels.rs `live_in`).
                    true,
                ),
                sw("cal_week", "Calendar shows the week", "", false),
                sw(
                    "power_warnings",
                    "Warn before a shut down cuts something off",
                    "Shows downloads, calls, copies and recordings that Glass can see",
                    true,
                ),
                button(
                    "cc_layout",
                    "Tile layout",
                    "Drag tiles in Control Center with Edit",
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
                        caption: "Connect in the player\u{2019}s Queue",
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
                    sw(
                        "live_speak",
                        "Hold to speak",
                        "Your words while you hold the key (Keyboard Shortcuts)",
                        true,
                    ),
                    sw("live_privacy", "Mic and camera", "", true),
                    sw("live_timer", "Timers", "", true),
                    sw("live_stopwatch", "Stopwatch", "", true),
                    sw("live_download", "Downloads", "", true),
                    sw(
                        "steam_downloads",
                        "Steam and Epic downloads",
                        "Games Steam or Epic is downloading or updating, while Downloads is on",
                        true,
                    ),
                    sw("live_copy", "File copies", "", true),
                    sw("live_charging", "Charging", "", true),
                    sw(
                        "live_battery_fill",
                        "Battery fills when you plug in",
                        "A card with liquid up to your level",
                        true,
                    ),
                    sw("live_battery", "Low battery", "", true),
                    sw("live_calendar", "Next meeting", "", true),
                    sw(
                        "mirror_chip",
                        "Camera mirror on a meeting",
                        "A small button on the meeting's pill shows how you look",
                        true,
                    ),
                    sw("live_bluetooth", "Bluetooth device connected", "", true),
                    sw("live_earbuds", "Earbuds battery", "", true),
                    sw("live_focus", "Focus on and off", "", true),
                    sw("live_game", "Game mode", "", true),
                    sw("live_copied", "Copied to clipboard", "", true),
                    sw("live_shelf", "File shelf", "", true),
                    sw(
                        "shelf_shots",
                        "New screenshots on the shelf",
                        "The newest three, ready to drag. Needs File shelf",
                        true,
                    ),
                    sw(
                        "phone_send",
                        "Send a file to your phone",
                        "A Phone button on the shelf shows a code to scan. Private networks only. Windows may ask about its firewall once",
                        true,
                    ),
                    sw(
                        "live_port",
                        "Port you plugged into",
                        "A side view shows the socket",
                        true,
                    ),
                    sw("live_rain", "Rain coming", "", true),
                    sw("live_vpn", "VPN", "", true),
                    sw("live_hotspot", "Hotspot", "", true),
                    sw(
                        "ai_status",
                        "AI helpers",
                        "A helper in a terminal shows when it works, needs you or is done",
                        true,
                    ),
                    sw(
                        "ai_ask",
                        "Ask on the island",
                        "Allow or Deny a helper\u{2019}s command with a click. Needs set-up first, see below",
                        false,
                    ),
                    button(
                        "ai_ask_lines",
                        "Set up Ask on the island",
                        "Shows the lines to add to Claude Code. Glass never changes its settings",
                        "Show lines",
                    ),
                ],
            ),
            sec(
                "Teleprompter",
                &[
                    button(
                        "prompter_edit",
                        "Your script",
                        "Saved on this laptop only",
                        "Edit script\u{2026}",
                    ),
                    slider(
                        "prompter_speed",
                        "Speed",
                        "Words a minute",
                        (80, 220, 130),
                        "",
                    ),
                    ch(
                        "prompter_size",
                        "Text size",
                        "",
                        &[("Small", "18"), ("Medium", "22"), ("Large", "28")],
                        "22",
                    ),
                    sw(
                        "prompter_auto",
                        "Open by itself in a call",
                        "When you have a script",
                        false,
                    ),
                ],
            ),
            sec(
                "Priority",
                &[
                    priority("prio_call", "Calls"),
                    priority("prio_timer_done", "Timer done"),
                    priority("prio_recording", "Screen recording"),
                    priority("prio_friday", "FRIDAY"),
                    priority("prio_meeting", "Meeting soon"),
                    priority("prio_battery", "Low battery"),
                    priority("prio_timer", "Timer"),
                    priority("prio_music", "Music (while playing)"),
                    priority("prio_download", "Downloads"),
                    priority("prio_lap", "Stopwatch"),
                    priority("prio_charging", "Charging"),
                    priority("prio_bluetooth", "Bluetooth"),
                    priority("prio_rain", "Rain coming"),
                    priority("prio_focus", "Focus"),
                    priority("prio_game", "Game mode"),
                    priority("prio_copied", "Copied"),
                ],
            ),
            sec(
                "Lyrics sources, asked from the top",
                &[
                    sw(
                        "lyrics_src_folder",
                        "Your folder",
                        "\"Artist - Title\" .lrc or .txt files, always asked first",
                        true,
                    ),
                    source(
                        "lyrics_src_lrclib",
                        "LRCLIB",
                        "Synced; the exact song, then a search",
                    ),
                    source(
                        "lyrics_src_lrcmux",
                        "Lrcmux",
                        "Synced (relays Musixmatch and others)",
                    ),
                    source("lyrics_src_genius", "Genius", "Plain text only"),
                    source("lyrics_src_script", "Your script", "Set below"),
                    source("lyrics_src_custom", "Your server", "Set below"),
                ],
            ),
            sec(
                "Your lyrics",
                &[
                    Row {
                        key: "lyrics_folder",
                        title: "Lyrics folder",
                        caption: "Empty: the Lyrics folder in Music",
                        ctl: Ctl::Text(""),
                    },
                    button(
                        "lyrics_folder_browse",
                        "Choose the lyrics folder",
                        "",
                        "Browse\u{2026}",
                    ),
                    button("lyrics_open", "Open the lyrics folder", "", "Open"),
                    Row {
                        key: "lyrics_script",
                        title: "Your script",
                        caption: "Full path to an .exe, .ps1, .py, .bat or .cmd file",
                        ctl: Ctl::Text(""),
                    },
                    button(
                        "lyrics_script_browse",
                        "Choose your script",
                        "",
                        "Browse\u{2026}",
                    ),
                    Row {
                        key: "lyrics_custom_url",
                        title: "Your lyrics server",
                        caption: "An https address with {title} after the \"?\"; {artist} and {duration} too",
                        ctl: Ctl::Text(""),
                    },
                ],
            ),
        ],
    },
    Page {
        name: "Notifications",
        glyph: '\u{ea8f}',
        color: 0xffff3b30,
        group: false,
        words: "banners do not disturb dnd focus preview alerts eye breaks rest presenter projector share",
        sections: &[sec(
            "",
            &[
                sw(
                    "dnd",
                    "Do Not Disturb",
                    "No banners; notifications wait in Notification Center",
                    false,
                ),
                button("sample_banner", "Preview", "Shows a sample banner", "Show"),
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
                sw(
                    "login_code_chip",
                    "Copy login codes",
                    "A message with a one-time code gets a Copy button",
                    true,
                ),
                sw(
                    "message_time_chip",
                    "Remind me button",
                    "A message that names a time gets a button to be reminded then. Only the time is saved, never its words",
                    true,
                ),
                button(
                    "win_notifications",
                    "Which apps can notify you",
                    "Set per app in Windows",
                    "Windows Settings\u{2026}",
                ),
                sw(
                    "eye_breaks",
                    "Eye breaks",
                    "Island pill every 20 min, not in calls, games, Focus or full screen",
                    false,
                ),
                sw(
                    "presenter_auto",
                    "Presenter mode on a mirrored screen",
                    "No pop-ups; they go to Notification Center. Calls too. Some Windows pop-ups can still show. Sharing in a call is not noticed: use the Control Center tile",
                    true,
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
                &[
                    ch(
                        "focus",
                        "Focus",
                        "Banners wait in Notification Center",
                        FOCUS,
                        "",
                    ),
                    button(
                        "open_focus",
                        "Allowed apps and timers",
                        "In Control Center",
                        "Open Focus\u{2026}",
                    ),
                ],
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
                sw(
                    "google_calendar",
                    "Google Calendar events",
                    "Uses the Google sign-in saved on this PC, when there is one",
                    true,
                ),
                info("calendar_links", "Google Calendar", ""),
                Row {
                    key: crate::facts::CALENDAR,
                    title: "Add a calendar",
                    caption: "Paste its secret address in iCal format (https://\u{2026}.ics); Enter adds it. Kept in Windows Credential Manager",
                    ctl: Ctl::Secret,
                },
                button("calendar_1", "Calendar 1", "", "Remove"),
                button("calendar_2", "Calendar 2", "", "Remove"),
                button("calendar_3", "Calendar 3", "", "Remove"),
                button("calendar_4", "Calendar 4", "", "Remove"),
                button("calendar_5", "Calendar 5", "", "Remove"),
                button("calendar_6", "Calendar 6", "", "Remove"),
                button("calendar_7", "Calendar 7", "", "Remove"),
                button("calendar_8", "Calendar 8", "", "Remove"),
                button("calendar_clear", "Remove all calendars", "", "Remove"),
            ],
        )],
    },
    Page {
        name: "Desktop and Widgets",
        glyph: '\u{f0e2}',
        color: 0xff30b0c7,
        group: false,
        words: "widgets wallpaper desktop menu screen time stacks dim aurora ocean sky fireflies depth rain snow",
        sections: &[
            sec(
                "",
                &[
                    button(
                        "edit_widgets",
                        "Widgets on the desktop",
                        "Add, remove and resize them",
                        "Edit Widgets\u{2026}",
                    ),
                    sw(
                        "dim_widgets",
                        "Dim widgets",
                        "Widgets fade while an app is in front",
                        false,
                    ),
                    sw(
                        "clock_rests_on_battery",
                        "Clock second hand rests on battery",
                        "It moves again when you plug in",
                        true,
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
                "Moving wallpaper",
                &[
                    sw(
                        "velvet_wallpaper",
                        "Moving wallpaper",
                        "Glass animates your desktop. Off: your Windows picture",
                        false,
                    ),
                    ch(
                        SCENE,
                        "Scene",
                        "Picking one also turns it on",
                        &[
                            ("Velvet", "velvet"),
                            ("Depth photo", "depth"),
                            ("Living sky", "sky"),
                            ("Aurora", "aurora"),
                            ("Colour drift", "drift"),
                            ("Ocean", "ocean"),
                            ("Fireflies", "fireflies"),
                        ],
                        "velvet",
                    ),
                    sw(
                        "depth_motion",
                        "Depth follows the pointer",
                        "Your Windows picture leans a little",
                        true,
                    ),
                    ch(
                        "depth_clock",
                        "Clock in the picture",
                        "",
                        &[("Off", "off"), ("Behind", "behind"), ("In front", "front")],
                        "behind",
                    ),
                    button(
                        "depth_subject",
                        "Main subject",
                        "Wrong or not found? Draw a box around it",
                        "Choose\u{2026}",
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
                        "Motion",
                        "Set to 0 for a still picture",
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
                        "Light by day and dark at night while the moving wallpaper is on",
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
            sec(
                "Weather",
                &[
                    sw(
                        "window_weather",
                        "Rain and snow on the desktop",
                        "Follows the weather. Set your city in General first",
                        true,
                    ),
                    button(
                        "weather_try",
                        "Try it",
                        "Snow for 20 seconds, then rain for 20",
                        "Show",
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
        words: "search web currency friday open windows reminders notes",
        sections: &[sec(
            "",
            &[
                sw(
                    "spotlight_web",
                    "Web results",
                    "\"Search the web\" in Spotlight, and Search, Translate and Define for selected text",
                    true,
                ),
                sw("spotlight_rates", "Currency conversion", "", true),
                sw("spotlight_friday", "Ask FRIDAY", "", true),
                sw(
                    "spotlight_windows",
                    "Open windows",
                    "Switch to a window by its app or title",
                    true,
                ),
                sw(
                    "spotlight_reminders",
                    "Add reminders",
                    "Type \"remind me to call at 5pm\"",
                    true,
                ),
                sw(
                    "spotlight_note",
                    "Add notes",
                    "Type \"note buy milk\", saved to Quick Notes",
                    true,
                ),
                sw(
                    "spotlight_winsettings",
                    "Settings pages",
                    "Windows and Glass pages and options",
                    true,
                ),
                sw(
                    "spotlight_laptop",
                    "Laptop commands",
                    "Dark mode, sound, brightness and more, with their switch in the row",
                    true,
                ),
                sw(
                    "spotlight_clips",
                    "Clipboard history",
                    "What you copy, in memory until you sign out. A password an app did not mark can be kept too",
                    false,
                ),
                button(
                    "spotlight_clips_clear",
                    "Clear clipboard history",
                    "Forgets every copy now",
                    "Clear",
                ),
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
                sw(
                    "games_moments",
                    "Clips and screenshots",
                    "On a game's page",
                    true,
                ),
                sw(
                    "games_profiles",
                    "Power, FPS cap and screen per game",
                    "Set on a game's page, given back after. For games started in the Games window. The FPS cap can need admin",
                    true,
                ),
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
                sw(
                    "key_control",
                    "Control Center",
                    "Ctrl+Alt+C. Word and Docs use it too",
                    false,
                ),
                sw(
                    "key_center",
                    "Notification Center",
                    "Ctrl+Alt+M. Word and Docs use it too",
                    false,
                ),
                sw("key_grab", "Grab", "Ctrl+Alt+Q", true),
                sw(
                    "key_pill",
                    "Selected text",
                    "Ctrl+Alt+X. Search, translate, define and more. On some keyboards Ctrl+Alt is AltGr",
                    true,
                ),
                sw(
                    "key_prompter",
                    "Teleprompter",
                    "Ctrl+Alt+J, once you have written a script",
                    true,
                ),
                sw(
                    "key_pin",
                    "Pin a piece of a window",
                    "Ctrl+Alt+K. Always in Spotlight too: type pin",
                    false,
                ),
                ch(
                    "speak_key",
                    "Hold to speak",
                    "Words stay on this laptop. Let go to open them in Spotlight. Other apps do not get the key while this is on",
                    &[("Off", "Off"), ("F9", "F9"), ("Ctrl+Alt+Z", "Ctrl+Alt+Z")],
                    "Off",
                ),
                ch(
                    "speak_language",
                    "Spoken language",
                    "English only, with that Windows language installed",
                    &[
                        ("As Windows", "Same as Windows"),
                        ("English (UK)", "English (UK)"),
                        ("English (US)", "English (US)"),
                    ],
                    "Same as Windows",
                ),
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
                    &[
                        ("Area", "Area"),
                        ("Window", "Window"),
                        ("Screen", "Screen"),
                        ("Scrolling", "Scrolling"),
                    ],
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
                    ch(
                        "memory",
                        "Memory",
                        "Closed panels stay ready (Fast), leave after 10 minutes (Balanced) or after 30 seconds (Small). Once gone they open slower.",
                        &[
                            ("Fast", "fast"),
                            ("Balanced", "balanced"),
                            ("Small", "small"),
                        ],
                        "fast",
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
                    button("show_whats_new", "What\u{2019}s new", "", "Show"),
                    button(
                        "show_setup",
                        "First-run setup",
                        "Glass colour, Dock side, menu bar style, power plans",
                        "Show",
                    ),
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
                        "Review\u{2026}",
                    ),
                    button(
                        "admin_audio",
                        "Restart Windows Audio",
                        "Interrupts active calls and playback",
                        "Review\u{2026}",
                    ),
                    button(
                        "admin_temp",
                        "Clean Windows Temp",
                        "Old temporary files only \u{b7} permanent",
                        "Review\u{2026}",
                    ),
                ],
            ),
            sec(
                "Updates",
                &[
                    info(
                        "about_memory",
                        "Resident memory",
                        "Glass and HUD together \u{b7} active goal 150 MB",
                    ),
                    info("about_pair", "Current files", "Glass and ModePicker"),
                    info(
                        "about_previous",
                        "Rollback files",
                        "File presence only \u{b7} recovery requires confirmation",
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
                        "Restore\u{2026}",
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
    #[cfg(test)]
    if let Some(pages) = TEST_PAGES.get() {
        return pages;
    }
    static ALL: std::sync::OnceLock<Vec<Page>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| with_extra(crate::extra::load()))
}
fn with_extra(extra: Vec<Page>) -> Vec<Page> {
    let (about, rest) = BUILT_IN.split_last().expect("About");
    let mut all = rest.to_vec();
    all.extend(extra);
    all.push(*about);
    all
}
#[cfg(test)]
thread_local! {
    static TEST_PAGES: std::cell::Cell<Option<&'static [Page]>> = const { std::cell::Cell::new(None) };
}
/// This test thread's catalogue has these extra pages.
#[cfg(test)]
pub fn set_extra(extra: Vec<Page>) {
    TEST_PAGES.set(Some(with_extra(extra).leak()));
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
/// Everyday words for a row that its own text does not say.
fn aliases(key: &str) -> &'static str {
    match key {
        crate::LIQUID => "blur see-through clear transparency",
        "glass_colour" => "tint",
        SCENE | "velvet_wallpaper" => "live animated background wallpaper",
        "bar_24h" => "time format",
        "flash_guard" => "flashbang bright",
        "oled_rest" | "oled_protection" => "burn-in",
        "spotlight_clips" => "copy paste",
        "speak_key" => "dictation voice microphone",
        "key_pill" => "selection",
        "prompter_edit" => "teleprompter autocue",
        "games_profiles" => "fps refresh rate hz gpu",
        "glass_fog" => "rain snow weather mist",
        "bar_app_glass" => "clearer more solid hidden different apps",
        "ai_ask" | "ai_ask_lines" => "claude code hook permission approve",
        "phone_send" => "qr share iphone android",
        "memory" => "ram gpu release",
        "message_time_chip" => "reminder",
        _ => "",
    }
}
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
                    "{} {} {} {} {}",
                    row.caption,
                    section.header,
                    page.name,
                    row.key,
                    aliases(row.key)
                )
                .to_lowercase()
                .replace('_', " ");
                let options = match row.ctl {
                    Ctl::Choice(o, _) => o.iter().map(|o| o.0).collect::<Vec<_>>().join(" "),
                    Ctl::Colours => COLOURS.iter().map(|o| o.0).collect::<Vec<_>>().join(" "),
                    Ctl::Anim(_) => "speed slower normal faster".into(),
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
/// Where the row of `key` stands (its first place).
pub fn find_row(key: &str) -> Option<Found> {
    pages().iter().enumerate().find_map(|(page, p)| {
        p.sections.iter().enumerate().find_map(|(section, s)| {
            let row = s.rows.iter().position(|r| r.key == key)?;
            Some(Found { page, section, row })
        })
    })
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
/// An ordered row's id in its list's setting.
fn list_id(key: &str) -> &str {
    let key = key.strip_prefix("prio_").unwrap_or(key);
    key.strip_prefix("lyrics_src_").unwrap_or(key)
}
/// The rows of the list kept in `list`, as the saved comma list orders them: unknown ids are
/// ignored and missing ones follow in catalogue order (bar activities.rs and lyrics.rs).
pub fn ordered(list: &str, saved: Option<&str>) -> Vec<&'static Row> {
    let mut rows: Vec<_> = pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .filter(|r| matches!(r.ctl, Ctl::Ordered { list: l, .. } if l == list))
        .collect();
    let saved: Vec<&str> = saved.map_or(vec![], |v| v.split(',').map(str::trim).collect());
    rows.sort_by_key(|r| {
        saved
            .iter()
            .position(|id| *id == list_id(r.key))
            .unwrap_or(saved.len())
    });
    rows
}
/// The list setting and its new value after the row `key` moves up one place.
pub fn moved_up(key: &str, get: impl Fn(&str) -> Option<String>) -> Option<(&'static str, String)> {
    let list = pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .find_map(|r| match r.ctl {
            Ctl::Ordered { list, .. } if r.key == key => Some(list),
            _ => None,
        })?;
    let mut rows = ordered(list, get(list).as_deref());
    let at = rows.iter().position(|r| r.key == key).filter(|&i| i > 0)?;
    rows.swap(at, at - 1);
    let ids: Vec<_> = rows.iter().map(|r| list_id(r.key)).collect();
    Some((list, ids.join(",")))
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
    // Paths and addresses stay out of a new V2 file (bar/src/config.rs); hardware is not a setting.
    const NEVER: [&str; 5] = [
        "lyrics_folder",
        "lyrics_script",
        "lyrics_custom_url",
        "keyboard_light",
        "weather_search",
    ];
    key != "live_controls"
        && !NEVER.contains(&key)
        && (ours
            || LEGACY.contains(&key)
            || key.starts_with("anim_")
                && key.len() < 64
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}
/// Controls no V2 part reads: never shown (test `no_placeholder_rows`).
/// Extra pages' keys are read by the program that ships them.
#[cfg(test)]
pub fn soon(key: &str) -> bool {
    let status = crate::store::status(key);
    (status.starts_with("coming") || status.starts_with("not read")) && !extra_key(key)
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
    assert!(titles("frosted").contains(&"Liquid Glass"));
    assert_eq!(titles("refraction")[0], "Appearance");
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
fn windows_key_row_sits_with_the_menu_bar_and_reaches_the_bar() {
    let rows = pages()
        .iter()
        .flat_map(|p| p.sections)
        .map(|s| s.rows)
        .find(|r| r.iter().any(|r| r.key == "bar_fullscreen"))
        .expect("menu bar section");
    let at = rows
        .iter()
        .position(|r| r.key == "bar_fullscreen")
        .expect("at");
    let row = &rows[at + 1];
    assert_eq!(row.key, "bar_winkey");
    assert_eq!(
        row.title,
        "Show the menu bar when I press the Windows key in a game"
    );
    assert!(matches!(row.ctl, Ctl::Switch(true)));
    assert!(
        !rows[at].caption.contains("always"),
        "games can show it now"
    );
    assert!(
        crate::store::targets("bar_winkey")[0].1,
        "written for the bar"
    );
    assert_eq!(crate::store::status("bar_winkey"), "live (bar reloads)");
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
                "memory",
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

/// "Dark" is Windows' look, not dark glass: over a white page Settings stays light.
#[test]
fn appearance_says_what_glass_follows() {
    let row = (pages().iter().flat_map(|p| p.sections))
        .flat_map(|s| s.rows)
        .find(|r| r.key == "appearance")
        .expect("appearance");
    assert!(
        row.caption.contains("Glass follows what is behind it"),
        "{}",
        row.caption
    );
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
fn one_liquid_glass_slider_and_no_row_of_a_removed_key() {
    let rows = || pages().iter().flat_map(|p| p.sections).flat_map(|s| s.rows);
    let glass: Vec<_> = rows()
        .map(|r| r.key)
        .filter(|k| k.starts_with("glass_") && !["glass_sounds", "glass_fog"].contains(k))
        .collect();
    assert_eq!(glass, ["glass_colour", "glass_liquid"]);
    let row = rows().find(|r| r.key == "glass_liquid").expect("slider");
    assert_eq!(row.title, "Liquid Glass");
    // 100 is no longer a clear plate: it has the frost of the old 40.
    assert_eq!(
        row.caption,
        "100: most liquid, bends what is behind it. 0: frosted"
    );
    assert!(matches!(
        row.ctl,
        Ctl::Slider {
            min: 0,
            max: 100,
            def: 100,
            unit: "%"
        }
    ));
    assert_eq!(
        crate::store::status("glass_liquid"),
        "live (every open surface)"
    );
    for key in [
        "iphone_style",
        "highlights",
        "solid_glass",
        "anim_glass_colour",
    ] {
        assert!(rows().any(|r| r.key == key), "{key}");
    }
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
#[test]
fn page_text_is_not_double_encoded() {
    // UTF-8 read as Windows-1252 and saved again always leaves one of these.
    let bad = |s: &str| s.contains(['\u{c2}', '\u{c3}']) || s.contains("\u{e2}\u{20ac}");
    for p in pages() {
        for s in p.sections {
            for r in s.rows {
                let text = match &r.ctl {
                    Ctl::Button(t) | Ctl::Info(t) => t,
                    _ => "",
                };
                for t in [p.name, s.header, r.title, r.caption, text] {
                    assert!(!bad(t), "{}: {t}", r.key);
                }
            }
        }
    }
}
#[test]
fn every_built_in_button_has_a_handler() {
    let handlers = [
        include_str!("lib.rs"),
        include_str!("apply.rs"),
        include_str!("facts.rs"),
    ];
    for r in BUILT_IN
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
    {
        if !matches!(r.ctl, Ctl::Button(_)) {
            continue;
        }
        // A match arm or an `Action::Button` pattern, not just any mention of the key.
        let arms = ["\" =>", "\" |", "\" if ", "\")"].map(|end| format!("\"{}{end}", r.key));
        // An arm rustfmt wrapped: `| "key"` at the start of a line.
        let wrapped = format!("| \"{}\"", r.key);
        assert!(
            handlers.iter().any(|h| h.contains(&wrapped))
                || arms
                    .iter()
                    .enumerate()
                    .any(|(i, a)| handlers.iter().any(|h| if i == 3 {
                        h.contains(&format!("Action::Button({a}"))
                    } else {
                        h.contains(a.as_str())
                    })),
            "{} has no handler",
            r.key
        );
    }
}
#[test]
fn restored_v1_rows_exist() {
    for (page, keys) in [
        ("General", &["keyboard_light", "weather_search"][..]),
        ("Menu Bar", &["music_bars_sound"][..]),
        (
            "Island and Live Activities",
            &[
                "prio_call",
                "prio_copied",
                "lyrics_src_folder",
                "lyrics_src_custom",
                "lyrics_folder",
                "lyrics_open",
                "lyrics_script",
                "lyrics_custom_url",
            ][..],
        ),
        ("Notifications", &["win_notifications"][..]),
        ("Focus", &["open_focus"][..]),
        ("Calendar", &["calendar_1", "calendar_8"][..]),
        ("Desktop and Widgets", &["edit_widgets"][..]),
        ("About", &["show_whats_new", "show_setup"][..]),
    ] {
        let p = pages().iter().find(|p| p.name == page).expect("page");
        for key in keys {
            assert!(
                p.sections
                    .iter()
                    .flat_map(|s| s.rows)
                    .any(|r| r.key == *key),
                "{page}: {key}"
            );
        }
    }
    let spacing = pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .find(|r| r.key == "bar_spacing")
        .expect("spacing");
    assert!(matches!(spacing.ctl, Ctl::Choice(o, _) if o.iter().any(|o| o.1 == "float")));
}
#[test]
fn private_inputs_are_never_imported() {
    for key in [
        "lyrics_folder",
        "lyrics_script",
        "lyrics_custom_url",
        "keyboard_light",
        "weather_search",
    ] {
        assert!(!known(key), "{key}");
    }
    assert!(known("lyrics_src_genius") && known("anim_menus_speed"));
}
#[test]
fn speed_rows_reach_a_reader() {
    // The files whose motion is resolved from the saved settings.
    let readers = [
        include_str!("lib.rs"),
        include_str!("../../bar/src/animations.rs"),
        include_str!("../../bar/src/preview.rs"),
        include_str!("../../bar/src/center/list.rs"),
        include_str!("../../bar/src/center/mod.rs"),
        include_str!("../../bar/src/center/gallery.rs"),
        include_str!("../../control-center/src/motion.rs"),
        include_str!("../../control-center/src/ui.rs"),
        include_str!("../../games-window/src/app.rs"),
        include_str!("../../glass/src/apps.rs"),
        include_str!("../../glass/src/mission.rs"),
        include_str!("../../glass/src/search.rs"),
        include_str!("../../hud/src/look.rs"),
        include_str!("../../hud/src/lib.rs"),
        include_str!("../../dock/src/lib.rs"),
    ];
    let mut n = 0;
    for r in pages().iter().flat_map(|p| p.sections).flat_map(|s| s.rows) {
        let Ctl::Anim(speed) = r.ctl else { continue };
        assert_eq!(speed, format!("{}_speed", r.key));
        let id = format!("\"{}\"", r.key.strip_prefix("anim_").expect("anim id"));
        assert!(
            readers.iter().any(|f| f.contains(&id)),
            "{}: no reader",
            r.key
        );
        assert!(!soon(speed), "{speed}");
        n += 1;
    }
    assert_eq!(n, 28);
}
/// Every animation switch must time some motion outside the Settings window. A source match
/// on the resolve call (`Preset::X, "id")`, `fresh("id")`, `motion("id")`, `=> "id"`), not proof of use.
#[test]
fn every_animation_switch_has_a_reader() {
    let readers: String = [
        include_str!("../../bar/src/animations.rs"),
        include_str!("../../bar/src/draw.rs"),
        include_str!("../../bar/src/preview.rs"),
        include_str!("../../bar/src/center/list.rs"),
        include_str!("../../bar/src/center/mod.rs"),
        include_str!("../../bar/src/center/gallery.rs"),
        include_str!("../../bar/src/center/widgets.rs"),
        include_str!("../../control-center/src/motion.rs"),
        include_str!("../../control-center/src/ui.rs"),
        include_str!("../../games-window/src/app.rs"),
        include_str!("../../games-window/src/app/flight.rs"),
        include_str!("../../glass/src/apps.rs"),
        include_str!("../../glass/src/mission.rs"),
        include_str!("../../glass/src/search.rs"),
        include_str!("../../hud/src/look.rs"),
        include_str!("../../hud/src/lib.rs"),
        include_str!("../../dock/src/lib.rs"),
        include_str!("../../desktop-extras/src/cli.rs"),
        include_str!("lib.rs"),
    ]
    .concat()
    .split_whitespace()
    .collect();
    // Gates that `Motion::resolve` itself reads for every animation.
    let gates = [
        "anim_follow_windows",
        "anim_battery_simple",
        "anim_game_pause",
        "anim_live_fps",
    ];
    let dead: Vec<_> = pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .filter(|r| !gates.contains(&r.key))
        .filter_map(|r| r.key.strip_prefix("anim_"))
        .filter(|id| {
            ![
                format!(",\"{id}\")"),
                format!(",\"{id}\",|"),
                format!("fresh(\"{id}\")"),
                format!("motion(\"{id}\")"),
                // The Dock's `Motions::of` and Control Center's `bounce`.
                format!("read(\"{id}\")"),
                format!(",\"{id}\",["),
                // Ids picked by a match or an `if` before the resolve call.
                format!("=>\"{id}\""),
                format!("{{\"{id}\""),
                format!("\"{id}\"}}"),
            ]
            .iter()
            .any(|call| readers.contains(call))
        })
        .collect();
    assert!(dead.is_empty(), "no reader: {dead:?}");
}
#[test]
fn priority_and_source_rows_match_their_readers() {
    let ids = |list: &str, prefix: &str| {
        pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .filter(|r| matches!(r.ctl, Ctl::Ordered { list: l, .. } if l == list))
            .map(|r| r.key.strip_prefix(prefix).expect("prefix"))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("live_order", "prio_"), bar::activities::DEFAULT_ORDER);
    let all = [
        ("lyrics_network", "1"),
        ("lyrics_script", r"C:\Fixture\lyrics.cmd"),
        ("lyrics_custom_url", "https://example.invalid/?t={title}"),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()));
    let bar = bar::lyrics::Options::from_values(&all.into()).sources();
    assert_eq!(ids("lyrics_order", "lyrics_src_"), bar);
}
/// The rows of the 25 Dec features: on until switched off, saved where their reader looks.
#[test]
fn new_feature_rows_are_on_and_live() {
    for (key, title, status) in [
        (
            glass_sys::muted_talk::KEY,
            "Tell me when I talk while muted",
            "live (at once)",
        ),
        (
            "pause_on_headphones_out",
            "Pause when headphones come out",
            "live (bar reloads)",
        ),
        ("ai_status", "AI helpers", "live (bar reloads)"),
        (
            "login_code_chip",
            "Copy login codes",
            "live (Notification Center reloads)",
        ),
        (
            "hold_to_shut_down",
            "Little lid on Shut Down",
            "live (bar reloads)",
        ),
        (
            "dock_sound_marks",
            "Show which app makes sound",
            "live (Dock, at once)",
        ),
        (
            "steam_downloads",
            "Steam and Epic downloads",
            "live (bar reloads)",
        ),
        ("anim_nc_stack", "Notification stacks", "live (bar reloads)"),
        ("anim_friday_rings", "Assistant rings", "live (bar reloads)"),
        (
            "google_calendar",
            "Google Calendar events",
            "live (bar reloads)",
        ),
        (
            "clock_rests_on_battery",
            "Clock second hand rests on battery",
            "live (Notification Center reloads)",
        ),
    ] {
        let mut rows = pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .filter(|r| r.key == key);
        let row = rows.next().unwrap_or_else(|| panic!("{key} row"));
        assert!(rows.next().is_none(), "{key} twice");
        assert_eq!(row.title, title);
        assert!(matches!(row.ctl, Ctl::Switch(true) | Ctl::Anim(_)), "{key}");
        assert_eq!(crate::store::status(key), status, "{key}");
    }
}
/// The round 5 rows: the owner's default, a reader in the part that acts on it, the right page
/// and a status that says when it takes effect.
#[test]
fn round_five_rows_have_their_defaults_and_readers() {
    let velvet = include_str!("../../desktop-extras/src/velvet.rs");
    let care = include_str!("../../desktop-extras/src/cli.rs");
    let bar = include_str!("../../bar/src/activities.rs");
    let island = include_str!("../../bar/src/config.rs");
    for (page, key, def, reader, status) in [
        (
            "Appearance",
            "saver_glass",
            true,
            include_str!("../../glass-sys/src/tint.rs"),
            "live (within a second or two)",
        ),
        (
            "Appearance",
            "press_light",
            true,
            include_str!("../../glass-ui/src/liquid.rs"),
            "live (next click)",
        ),
        (
            "Appearance",
            "oled_rest",
            true,
            care,
            "live (shell reloads)",
        ),
        (
            "Appearance",
            "flash_guard",
            false,
            care,
            "live (shell reloads)",
        ),
        (
            "General",
            "glass_sounds",
            true,
            include_str!("../../glass-sys/src/sounds.rs"),
            "live (at once)",
        ),
        (
            "General",
            "lift_subject",
            true,
            include_str!("../../glass-sys/src/file_tools/lift.rs"),
            "live (next picture)",
        ),
        (
            "Desktop and Widgets",
            "velvet_wallpaper",
            false,
            velvet,
            "live (shell reloads)",
        ),
        (
            "Desktop and Widgets",
            "depth_motion",
            true,
            velvet,
            "live (shell reloads)",
        ),
        (
            "Desktop and Widgets",
            "window_weather",
            true,
            include_str!("../../desktop-extras/src/weather.rs"),
            "live (shell reloads)",
        ),
        (
            "Island and Live Activities",
            "live_battery_fill",
            true,
            bar,
            "live (bar reloads)",
        ),
        (
            "Island and Live Activities",
            "mirror_chip",
            true,
            bar,
            "live (bar reloads)",
        ),
        (
            "Island and Live Activities",
            "live_speak",
            true,
            island,
            "live (bar reloads)",
        ),
        (
            "Island and Live Activities",
            "prompter_auto",
            false,
            include_str!("../../bar/src/preview.rs"),
            "live (bar reloads)",
        ),
        (
            "Spotlight",
            "spotlight_clips",
            false,
            include_str!("../../glass-sys/src/file_tools/clips.rs"),
            "live (bar reloads)",
        ),
        (
            "Games",
            "games_profiles",
            true,
            include_str!("../../games-window/src/model.rs"),
            "live (next Games open)",
        ),
    ] {
        let p = pages().iter().find(|p| p.name == page).expect("page");
        let row = p
            .sections
            .iter()
            .flat_map(|s| s.rows)
            .find(|r| r.key == key)
            .unwrap_or_else(|| panic!("{page}: {key}"));
        assert!(matches!(row.ctl, Ctl::Switch(d) if d == def), "{key}");
        assert!(reader.contains(key), "{key} has no reader");
        assert_eq!(crate::store::status(key), status, "{key}");
    }
    // The bar keeps only the keys on its own list.
    for key in [
        "live_battery_fill",
        "mirror_chip",
        "live_speak",
        "speak_key",
        "speak_language",
        "prompter_auto",
        "spotlight_clips",
        "spotlight_clips_clear",
        "bar_app_glass",
        "ai_ask",
        "phone_send",
        "shelf_shots",
    ] {
        assert!(bar::config::island_key(key), "{key}: dropped by the bar");
        assert!(
            crate::store::targets(key)[0].1,
            "{key}: not sent to the bar"
        );
    }
}
/// The round 5b rows: the owner's defaults (asking about a helper's command starts off), where
/// each is saved and when it counts.
#[test]
fn round_5b_rows_have_their_defaults_and_places() {
    let bar = "live (bar reloads)";
    for (page, key, def, status) in [
        ("Appearance", "glass_fog", true, "live (next panel opens)"),
        (
            "Notifications",
            "message_time_chip",
            true,
            "live (Notification Center reloads)",
        ),
        ("Island and Live Activities", "shelf_shots", true, bar),
        ("Island and Live Activities", "phone_send", true, bar),
        ("Island and Live Activities", "ai_ask", false, bar),
    ] {
        let found = find_row(key).unwrap_or_else(|| panic!("{key} row"));
        assert_eq!(pages()[found.page].name, page, "{key}");
        assert!(
            matches!(row(found).ctl, Ctl::Switch(d) if d == def),
            "{key}"
        );
        assert_eq!(crate::store::status(key), status, "{key}");
        assert_eq!(crate::store::targets(key)[0].1, status == bar, "{key}");
    }
    let list = row(find_row("bar_app_glass").expect("row"));
    assert_eq!(list.ctl, Ctl::List(""));
    assert!(crate::store::targets("bar_app_glass")[0].1);
    // Fog is asked for unless switched off, and the weather is read for it.
    let sky = include_str!("../../glass-sys/src/live/sky.rs");
    assert!(sky.contains("\"glass_fog\""));
    // Each word of the memory choice is one its reader knows.
    let memory = row(find_row("memory").expect("row"));
    let Ctl::Choice(options, "fast") = memory.ctl else {
        panic!("memory starts at Fast")
    };
    let secs = |v: &str| glass_sys::memory::keep(&format!("memory={v}")).map(|d| d.as_secs());
    let kept: Vec<_> = options.iter().map(|o| secs(o.1)).collect();
    assert_eq!(kept, [None, Some(600), Some(30)]);
}
/// A choice stores the very words its reader looks for, or a click does nothing.
#[test]
fn round_five_choices_store_their_readers_words() {
    for (key, def, reader) in [
        (
            SCENE,
            "velvet",
            include_str!("../../desktop-extras/src/velvet/scene.rs"),
        ),
        (
            "depth_clock",
            "behind",
            include_str!("../../desktop-extras/src/velvet/depth.rs"),
        ),
        ("speak_key", "Off", include_str!("../../bar/src/extras.rs")),
        (
            "speak_language",
            "Same as Windows",
            include_str!("../../glass-sys/src/dictate.rs"),
        ),
        ("shot_mode", "Area", include_str!("../../hud/src/logic.rs")),
    ] {
        let row = pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .find(|r| r.key == key)
            .unwrap_or_else(|| panic!("{key} row"));
        let Ctl::Choice(options, d) = row.ctl else {
            panic!("{key}: not a choice")
        };
        assert_eq!(d, def, "{key}");
        for (_, value) in options.iter().filter(|o| o.1 != def) {
            let word = format!("\"{value}\"");
            assert!(
                reader.contains(&word) || reader.contains(&word.to_lowercase()),
                "{key}: {value}"
            );
        }
    }
}
#[test]
fn everyday_words_find_the_right_row() {
    let first = |q: &str| {
        search(q)
            .into_iter()
            .find(|f| f.section != PAGE)
            .map(|f| row(f).key)
    };
    assert_eq!(first("blur"), Some("glass_liquid"));
    assert_eq!(first("lyrics"), Some("lyrics"));
    assert_eq!(first("ruby"), Some("glass_colour"));
    assert_eq!(first("24-hour"), Some("bar_24h"));
    assert_eq!(first("fireflies"), Some(SCENE));
    assert_eq!(first("zzz"), None);
}
#[test]
fn every_setup_step_asks_about_a_row_of_its_page() {
    for step in &SETUP {
        let page = pages().iter().find(|p| p.name == step.page).expect("page");
        let found = page
            .sections
            .iter()
            .flat_map(|s| s.rows)
            .any(|r| r.key == step.key);
        assert!(found || step.key.is_empty(), "{}", step.title);
    }
}
#[test]
fn bar_feature_rows_have_their_defaults_and_readers() {
    let row = |key: &str| {
        pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .find(|r| r.key == key)
            .unwrap_or_else(|| panic!("{key} row"))
    };
    let shell = include_str!("../../glass/src/keys.rs");
    let bar = include_str!("../../bar/src/preview.rs");
    let search = include_str!("../../glass/src/search.rs");
    for (key, def, reader, status) in [
        ("key_control", false, shell, "live (shell reloads)"),
        ("key_center", false, shell, "live (shell reloads)"),
        ("key_grab", true, shell, "live (shell reloads)"),
        ("bar_scroll", true, bar, "live (bar reloads)"),
        ("steam_downloads", true, bar, "live (bar reloads)"),
        ("power_warnings", true, bar, "live (bar reloads)"),
        ("presenter_auto", true, bar, "live (bar reloads)"),
        (
            "spotlight_windows",
            true,
            search,
            "live (next Spotlight open)",
        ),
        (
            "spotlight_reminders",
            true,
            search,
            "live (next Spotlight open)",
        ),
        ("spotlight_note", true, search, "live (next Spotlight open)"),
        (
            "spotlight_winsettings",
            true,
            search,
            "live (next Spotlight open)",
        ),
        (
            "eye_breaks",
            false,
            include_str!("../../glass/src/main.rs"),
            "live (within a second or two)",
        ),
        (
            "file_tools",
            true,
            include_str!("../../glass-sys/src/file_tools/mod.rs"),
            "live (next menu)",
        ),
    ] {
        assert!(matches!(row(key).ctl, Ctl::Switch(d) if d == def), "{key}");
        assert!(
            reader.contains(&format!("\"{key}\"")),
            "{key} has no reader"
        );
        assert_eq!(crate::store::status(key), status, "{key}");
    }
}
