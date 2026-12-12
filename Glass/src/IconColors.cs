// Icon colours (Settings > General "Icon Colours", the owner's picks): one switch for them all ("Colourful icons"; off =
// every icon back in the one ink colour, macOS style) and one switch per place. Each colour has a shade for the dark bar
// and a deeper one for the light bar, like the battery's.
using System;
using System.Windows.Media;

namespace Glass
{
    public static class IconColors
    {
        public class Item { public string Id, Name, Caption; public Item(string id, string name, string caption) { Id = id; Name = name; Caption = caption; } }

        public static readonly Item[] All =
        {
            new Item("battery", "Battery", "Green plugged in, yellow in Energy Saver or Max Battery, red at 20%"),
            new Item("bluetooth", "Bluetooth", "Blue while a device is connected"),
            new Item("mode", "Power mode", "The menu bar icon and the Battery menu: Silent teal, Work blue, Gaming purple, Turbo red, Max Battery yellow"),
            new Item("wifi", "Wi-Fi", "Amber when there's no internet, red when Wi-Fi is off"),
            new Item("sound", "Sound", "A red cross when muted"),
            new Item("weather_bar", "Weather in the menu bar", "The sun, cloud or rain in its own colour"),
            new Item("control_center", "Control Center", "Each switch in its own colour when on (Wi-Fi blue, Airplane orange, Focus purple…)"),
            new Item("hud", "Brightness and volume pop-up", "Brightness yellow, volume blue, mic red when muted"),
            new Item("wifi_menu", "Wi-Fi menu", "Signal bars and a lock on each network"),
            new Item("system", "System widget", "CPU, GPU and memory icons: green, amber, then red as the load goes up"),
            new Item("world_clock", "World Clock widget", "A sun or a moon by each city: day or night there"),
            new Item("screen_time", "Screen Time widget", "App icons, each bar in its app's colour"),
            new Item("clock", "Clock widget", "Its tint follows the sky: dawn, day, dusk, night"),
            new Item("weather_card", "Weather widget", "Its tint follows the weather: warm for sun, blue for rain"),
            new Item("dock_download", "Dock Downloads", "A progress ring on the Downloads stack while something downloads"),
        };

        public static event Action Changed;

        public static bool Any { get { return Settings.On("icon_color", true); } }
        public static bool On(string id) { return Any && Settings.On("icon_color_" + id, true); }

        // Light/dark switched (Appearance.Apply): everything re-picks its shade for the new bar
        public static void Refresh() { if (Changed != null) Changed(); }

        public static void Set(string key, bool on)
        {
            Settings.Set(key, on ? "1" : "0");
            if (Changed != null) Changed();
        }

        // The palette: dark-bar shade, light-bar shade
        public static Color Red { get { return Pick(255, 69, 58, 215, 0, 21); } }
        public static Color Orange { get { return Pick(255, 159, 10, 214, 110, 0); } }
        public static Color Yellow { get { return Pick(255, 214, 10, 178, 128, 0); } }
        public static Color Green { get { return Pick(48, 209, 88, 36, 138, 61); } }
        public static Color Teal { get { return Pick(64, 200, 224, 26, 147, 168); } }
        public static Color Blue { get { return Pick(10, 132, 255, 0, 102, 214); } }
        public static Color Purple { get { return Pick(191, 90, 242, 155, 63, 204); } }
        public static Color Indigo { get { return Pick(94, 92, 230, 88, 86, 214); } }
        static Color Pick(byte r, byte g, byte b, byte lr, byte lg, byte lb) { return Theme.Light ? Color.FromRgb(lr, lg, lb) : Color.FromRgb(r, g, b); }

        // A G-Helper mode's colour (null: the ink)
        public static Color? Mode(string mode)
        {
            if (!On("mode") || mode == null) return null;
            switch (mode)
            {
                case "Silent": return Teal;
                case "Work": return Blue;
                case "Gaming": case "Gaming on battery": return Purple;
                case "Turbo": return Red;
                case "Max Battery": return Yellow;
                default: return null;
            }
        }

        // Load 0-1: green, amber from 60%, red from 85%
        public static Color Load(double load) { return load >= 0.85 ? Red : load >= 0.6 ? Orange : Green; }

        // A weather code's colour (Open-Meteo codes, as Weather.Symbol): sun and lightning yellow, rain blue, snow ice blue,
        // cloud: null (the ink)
        public static Color? Weather(int code)
        {
            if (code <= 2 || code >= 95) return Yellow;
            if (code == 3 || code == 45 || code == 48) return null;
            if (code >= 71 && code <= 77 || code == 85 || code == 86) return Pick(170, 220, 255, 60, 140, 200);
            return Blue;
        }

        public static SolidColorBrush Brush(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }
    }
}
