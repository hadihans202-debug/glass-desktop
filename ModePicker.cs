// G-Helper Mode Picker
// Pops up when the charger is plugged in or removed and asks which G-Helper mode to use.
// Also warns when the battery gets low (20% and 10%) and when a weak charger (e.g. 45 W USB-C)
// can't keep up and the battery drains while plugged in.
// Switches modes with G-Helper's own direct hotkeys (Ctrl+Shift+Alt+F14..F20).
// If you ignore a popup it closes after a few seconds and nothing changes.
//
// Tray icon: shows the active mode. Left-click opens the control panel (live stats, the two mode choices,
// quick actions; the gear opens Settings with on/off switches for every alert and a few Windows tweaks).
// High-temp alert: if the CPU sits near its limit for 2 minutes while you're not gaming
// (no fullscreen app, not Turbo), it names the app that's heating it up.
// Low-memory alert: at 90% RAM it names the biggest apps so you can close one before things stutter.
// RTX 4070 watcher: when an everyday app keeps the RTX 4070 awake, offers to always run it on the
// integrated Radeon (Windows' per-app GPU preference, the same as Settings > Display > Graphics).
// Stay awake until downloads finish (tray menu): no sleep while the network/disk is busy, then hibernates
// (this laptop's Modern Standby can't be started by an app; hibernate saves everything and uses no battery).
// Sleep check: after waking, warns if it drained fast or got hot while it was supposed to be asleep.
// Break reminder: after 2 hours of use without a 5-minute pause, never in the middle of a fullscreen game.
// Shader caches: after an NVIDIA driver update, offers to clear the driver/DirectX shader caches.
// Headphones: if output falls back from headphones to the speakers while something plays, pauses it.
// Quiet wake: waking on battery away from home Wi-Fi mutes the speakers until you choose.
// Slash lighting: the lid strip plays a short animation for charger, finished downloads and heat/memory alerts.
// OLED care: auto-hide taskbar, screen off after locking, dark mode, and dimming a paused fullscreen game/video.
// Quick note: Ctrl+Alt+N opens a note box; notes go to Documents\Quick Notes.txt.
// Hotkeys: Ctrl+Alt+T pins the window in front on top, Ctrl+Alt+F4 force-closes a frozen app,
// Ctrl+Alt+S searches the selected text. Text snippets (;code + Space) come from Documents\Text Snippets.txt.
// Panel extras: a volume page (speaker button) with per-app sliders, and a Wi-Fi quick fix tile.
// Bluetooth batteries: connected headphones/controllers that report a level show as chips ("WH-1000XM5 80%").
// Low disk: warns when C: drops under 20 GB free (once a day at most, waits for a fullscreen game to end).
// Restart reminder: after 4 days without a restart (Shut down doesn't count: Fast Startup keeps the session).
//
// Low power: power changes arrive as Windows notifications; a 30 s timer reads the CPU temperature.
// Between popups it runs in Efficiency mode (EcoQoS) with its memory trimmed.
//
// Battery-time estimates use the real remaining energy and learn each mode's actual drain
// (stored in battery-stats.txt next to the exe). Other state lives in state.txt.
//
// Args:  --preview        show the plug/unplug popups on screen (no mode changes)
//        --render <dir>   save every popup as a PNG without showing anything
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;

static class Native
{
    // (declared once here; they used to be declared twice in different classes)
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)] public static extern int PdhOpenQuery(string source, IntPtr user, out IntPtr query);
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)] public static extern int PdhAddEnglishCounter(IntPtr query, string path, IntPtr user, out IntPtr counter);
    [DllImport("pdh.dll")] public static extern int PdhCollectQueryData(IntPtr query);
    [DllImport("pdh.dll")] public static extern int PdhCloseQuery(IntPtr query);
    [DllImport("setupapi.dll")] public static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wParam, string lParam, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vk);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern IntPtr RegisterPowerSettingNotification(IntPtr hwnd, ref Guid setting, int flags);
    [DllImport("kernel32.dll")] public static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] public static extern bool SetProcessWorkingSetSize(IntPtr process, IntPtr min, IntPtr max);
    [DllImport("kernel32.dll")] public static extern bool SetProcessInformation(IntPtr process, int infoClass, ref PowerThrottling info, int size);
    [DllImport("powrprof.dll")] public static extern uint CallNtPowerInformation(int level, IntPtr input, int inputLength, out BatteryState output, int outputLength);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool EnumDisplaySettings(string device, int mode, ref DEVMODE dm);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int ChangeDisplaySettingsEx(string device, ref DEVMODE dm, IntPtr hwnd, uint flags, IntPtr param);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder name, int max);
    [DllImport("user32.dll")] public static extern bool DestroyIcon(IntPtr icon);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
    [DllImport("kernel32.dll")] public static extern bool GlobalMemoryStatusEx(ref MemoryStatus status);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LastInput info);

    [StructLayout(LayoutKind.Sequential)]
    struct LastInput { public uint Size, Time; }

    // Seconds since the last keyboard/mouse/touch input
    public static int IdleSeconds()
    {
        var li = new LastInput { Size = 8 };
        return GetLastInputInfo(ref li) ? (int)(((uint)Environment.TickCount - li.Time) / 1000) : 0;
    }

    [DllImport("xinput1_4.dll")] static extern int XInputGetState(int pad, out PadState state);

    [StructLayout(LayoutKind.Sequential)]
    struct PadState { public uint Packet; public ushort Buttons; public byte LeftTrigger, RightTrigger; public short LX, LY, RX, RY; }

    static readonly uint[] padPackets = new uint[4];
    static bool noPads;

    // True if a game controller was used since the last call (Windows' idle time ignores controllers)
    public static bool PadUsed()
    {
        if (noPads) return false;
        bool used = false;
        try
        {
            for (int i = 0; i < 4; i++)
            {
                PadState s;
                if (XInputGetState(i, out s) != 0) continue; // not connected
                if (s.Packet != padPackets[i]) used = true;
                padPackets[i] = s.Packet;
            }
        }
        catch (DllNotFoundException) { noPads = true; }
        catch (EntryPointNotFoundException) { noPads = true; }
        return used;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct PowerThrottling { public uint Version, ControlMask, StateMask; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MemoryStatus
    {
        public uint Length, MemoryLoad;
        public ulong TotalPhys, AvailPhys, TotalPageFile, AvailPageFile, TotalVirtual, AvailVirtual, AvailExtendedVirtual;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    // SYSTEM_BATTERY_STATE: capacities in mWh, Rate in mW (negative = discharging)
    [StructLayout(LayoutKind.Sequential)]
    public struct BatteryState
    {
        public byte AcOnLine, BatteryPresent, Charging, Discharging, Spare1, Spare2, Spare3, Tag;
        public uint MaxCapacity, RemainingCapacity;
        public int Rate;
        public uint EstimatedTime, DefaultAlert1, DefaultAlert2;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DEVMODE
    {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
        public short dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra;
        public int dmFields;
        public int dmPositionX, dmPositionY, dmDisplayOrientation, dmDisplayFixedOutput;
        public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
        public short dmLogPixels;
        public int dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency;
        public int dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2, dmPanningWidth, dmPanningHeight;
    }

    // Efficiency mode on/off for this process
    public static void EcoQoS(bool on)
    {
        var t = new PowerThrottling { Version = 1, ControlMask = 1, StateMask = on ? 1u : 0u };
        SetProcessInformation(GetCurrentProcess(), 4, ref t, Marshal.SizeOf(t));
    }

    public static void TrimMemory()
    {
        GC.Collect();
        GC.WaitForPendingFinalizers();
        SetProcessWorkingSetSize(GetCurrentProcess(), (IntPtr)(-1), (IntPtr)(-1));
    }

    public static BatteryState Battery()
    {
        BatteryState s;
        CallNtPowerInformation(5, IntPtr.Zero, 0, out s, Marshal.SizeOf(typeof(BatteryState)));
        return s;
    }

    public static int Percent()
    {
        return (int)Math.Round(SystemInformation.PowerStatus.BatteryLifePercent * 100);
    }

    public static bool OnAc()
    {
        return SystemInformation.PowerStatus.PowerLineStatus == PowerLineStatus.Online;
    }

    // RAM in use, %
    public static int MemoryLoad()
    {
        var m = new MemoryStatus { Length = (uint)Marshal.SizeOf(typeof(MemoryStatus)) };
        return GlobalMemoryStatusEx(ref m) ? (int)m.MemoryLoad : -1;
    }

    // A game or video covering the whole screen
    public static bool FullscreenApp()
    {
        return FullscreenPid() != 0;
    }

    // Process id of the fullscreen app, or 0
    public static int FullscreenPid()
    {
        IntPtr h = GetForegroundWindow();
        if (h == IntPtr.Zero) return 0;
        var cls = new StringBuilder(64);
        GetClassName(h, cls, cls.Capacity);
        if (cls.ToString() == "Progman" || cls.ToString() == "WorkerW") return 0; // the desktop
        RECT r;
        if (!GetWindowRect(h, out r)) return 0;
        Rectangle s = Screen.FromHandle(h).Bounds;
        if (r.Left > s.Left || r.Top > s.Top || r.Right < s.Right || r.Bottom < s.Bottom) return 0;
        int pid;
        GetWindowThreadProcessId(h, out pid);
        return pid;
    }
}

// The ASUS ACPI device G-Helper talks to (same calls, same device ids)
static class Atk
{
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateFile(string name, uint access, uint share, IntPtr sec, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DeviceIoControl(IntPtr h, uint code, byte[] input, uint inputSize, byte[] output, uint outputSize, ref uint returned, IntPtr overlapped);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

    const uint DSTS = 0x53545344, DEVS = 0x53564544;
    const uint TempCpu = 0x00120094, BatteryLimit = 0x00120057;

    static int Call(uint method, uint device, int value)
    {
        IntPtr h = CreateFile("\\\\.\\ATKACPI", 0xC0000000, 3, IntPtr.Zero, 3, 0x80, IntPtr.Zero);
        if (h == new IntPtr(-1)) return int.MinValue;
        try
        {
            var input = new byte[16];
            BitConverter.GetBytes(method).CopyTo(input, 0);
            BitConverter.GetBytes(8u).CopyTo(input, 4);
            BitConverter.GetBytes(device).CopyTo(input, 8);
            BitConverter.GetBytes(value).CopyTo(input, 12);
            var output = new byte[16];
            uint returned = 0;
            return DeviceIoControl(h, 0x0022240C, input, 16, output, 16, ref returned, IntPtr.Zero)
                ? BitConverter.ToInt32(output, 0) : int.MinValue;
        }
        finally { CloseHandle(h); }
    }

    // CPU temperature in C, or -1
    public static int CpuTemp()
    {
        int r = Call(DSTS, TempCpu, 0);
        if (r == int.MinValue) return -1;
        r -= 65536;
        return r > 0 && r < 125 ? r : -1;
    }

    public static bool SetChargeLimit(int percent)
    {
        return Call(DEVS, BatteryLimit, percent) == 1;
    }
}

// Errors go to errors.log next to the exe instead of a crash dialog
static class Log
{
    static readonly string FilePath = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "errors.log");
    static readonly object gate = new object();

    public static void Write(object error)
    {
        try
        {
            lock (gate)
            {
                var info = new FileInfo(FilePath);
                if (info.Exists && info.Length > 256 * 1024) info.Delete(); // keep it small
                File.AppendAllText(FilePath, DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture) + "  " + error + Environment.NewLine);
            }
        }
        catch { }
    }
}

// Background work and getting back onto the UI thread
static class Bg
{
    public static Control Ui; // null in --render/--preview: work then runs inline

    public static void Run(Action work) { Run(work, null); }

    // failed runs on the UI thread if work throws (to reset an "already running" flag, so the button works again)
    public static void Run(Action work, Action failed)
    {
        if (Ui == null) { work(); return; }
        ThreadPool.QueueUserWorkItem(_ => { try { work(); } catch (Exception e) { Log.Write(e); if (failed != null) Post(failed); } });
    }

    public static void Post(Action action)
    {
        if (Ui != null && Ui.IsHandleCreated) Ui.BeginInvoke((Action)(() => { try { action(); } catch (Exception e) { Log.Write(e); } }));
        else action();
    }

    // Runs a command-line tool hidden; its output, or null if it failed or took longer than the limit (then it's ended)
    public static string Tool(string exe, string args, int timeoutMs)
    {
        try
        {
            var psi = new ProcessStartInfo(exe, args) { CreateNoWindow = true, UseShellExecute = false, RedirectStandardOutput = true };
            using (Process p = Process.Start(psi))
            {
                var output = p.StandardOutput.ReadToEndAsync();
                if (!p.WaitForExit(timeoutMs)) { try { p.Kill(); } catch { } return null; }
                return output.Wait(2000) ? output.Result : null;
            }
        }
        catch { return null; }
    }

    // Opens a file or folder as you (through Explorer), not as admin
    public static void Open(string path)
    {
        try { using (Process.Start("explorer.exe", "\"" + path + "\"")) { } } catch (Exception e) { Log.Write(e); }
    }
}

// Small key=value store in state.txt next to the exe. Safe from any thread; saves by writing a copy and
// swapping it in, so a crash or power cut mid-save can't empty the file.
static class State
{
    static readonly string FilePath = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "state.txt");
    static readonly object gate = new object();
    static Dictionary<string, string> values; // null until the file has been read
    static readonly Dictionary<string, string> unsaved = new Dictionary<string, string>(); // changes while it couldn't be read (null = removed)
    public static bool ReadOnly;              // --render: never write

    // false if the file exists but can't be read right now: try again later rather than treat it as empty
    static bool Load()
    {
        if (values != null) return true;
        var v = new Dictionary<string, string>();
        try
        {
            // A save that failed halfway can leave only state.txt.tmp (Windows' replace step may have removed the original)
            string path = !File.Exists(FilePath) && File.Exists(FilePath + ".tmp") ? FilePath + ".tmp" : FilePath;
            foreach (string line in File.ReadAllLines(path))
            {
                int i = line.IndexOf('=');
                if (i > 0) v[line.Substring(0, i)] = line.Substring(i + 1);
            }
        }
        catch (FileNotFoundException) { }
        catch (DirectoryNotFoundException) { }
        catch { return false; }
        bool merge = unsaved.Count > 0;
        foreach (var kv in unsaved) { if (kv.Value == null) v.Remove(kv.Key); else v[kv.Key] = kv.Value; }
        unsaved.Clear();
        values = v;
        if (merge) Save();
        return true;
    }

    public static void WriteAtomic(string path, string[] lines)
    {
        string tmp = path + ".tmp";
        using (var fs = new FileStream(tmp, FileMode.Create, FileAccess.Write))
        using (var w = new StreamWriter(fs, new UTF8Encoding(false, true)))
        {
            foreach (string line in lines) w.WriteLine(line);
            w.Flush();
            fs.Flush(true); // on disk before Replace, so a power cut can't leave an empty state.txt
        }
        if (File.Exists(path)) File.Replace(tmp, path, null);
        else File.Move(tmp, path);
    }

    static void Save()
    {
        if (ReadOnly) return;
        var lines = new List<string>();
        foreach (var kv in values) lines.Add(kv.Key + "=" + kv.Value);
        try { WriteAtomic(FilePath, lines.ToArray()); } catch (Exception e) { Log.Write(e); }
    }

    public static string Get(string key)
    {
        lock (gate)
        {
            string v;
            if (Load()) return values.TryGetValue(key, out v) ? v : null;
            return unsaved.TryGetValue(key, out v) ? v : null;
        }
    }

    public static long Long(string key)
    {
        long n;
        return long.TryParse(Get(key), out n) ? n : 0;
    }

    public static DateTime Time(string key)
    {
        long t = Long(key);
        return t > 0 && t < DateTime.MaxValue.Ticks ? new DateTime(t, DateTimeKind.Utc) : DateTime.MinValue;
    }

    // null removes the key
    public static void Set(string key, object value)
    {
        string s = value == null ? null : Convert.ToString(value, CultureInfo.InvariantCulture);
        lock (gate)
        {
            if (!Load()) { unsaved[key] = s; return; }
            if (s == null) values.Remove(key);
            else values[key] = s;
            Save();
        }
    }
}

static class GHelper
{
    // G-Helper direct hotkeys (Ctrl+Shift+Alt+Fn)
    public const byte GpuEco = 0x7D;      // F14
    public const byte GpuStandard = 0x7E; // F15

    // Mode slot -> hotkey. G-Helper only has direct hotkeys for slots 0-4.
    public static byte ModeKey(int mode)
    {
        switch (mode)
        {
            case 0: return 0x80; // F17 Balanced
            case 1: return 0x81; // F18 Turbo
            case 2: return 0x7F; // F16 Silent
            case 3: return 0x82; // F19
            case 4: return 0x83; // F20
            default: return 0;
        }
    }

    public static readonly string ConfigPath = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "GHelper", "config.json");

    static string config;
    static DateTime configWritten;

    // Re-read only when G-Helper has written it since last time
    static string Config()
    {
        try
        {
            DateTime written = File.GetLastWriteTimeUtc(ConfigPath);
            if (config == null || written != configWritten)
            {
                // read while G-Helper was writing it: cut off. Not kept (the charge limit fell back to 80 %); read again next time
                string text = File.ReadAllText(ConfigPath);
                if (text.TrimEnd().EndsWith("}") && text.Contains("performance_mode")) { config = text; configWritten = written; }
            }
        }
        catch { }
        return config ?? "";
    }

    public static int ConfigInt(string key, int fallback)
    {
        Match m = Regex.Match(Config(), "\"" + Regex.Escape(key) + "\"\\s*:\\s*(-?\\d+)");
        return m.Success ? int.Parse(m.Groups[1].Value) : fallback;
    }

    public static int ActiveMode()
    {
        return ConfigInt("performance_mode", -1);
    }

    public static bool Has(string key)
    {
        return Regex.IsMatch(Config(), "\"" + Regex.Escape(key) + "\"\\s*:");
    }

    public static string ModeName(int mode)
    {
        switch (mode)
        {
            case 0: return "Balanced";
            case 1: return "Turbo";
            case 2: return "Silent";
        }
        Match m = Regex.Match(Config(), "\"mode_name_" + mode + "\"\\s*:\\s*\"([^\"]*)\"");
        return m.Success ? m.Groups[1].Value : "Custom";
    }

    public static string ModeGlyph(string name)
    {
        switch (name)
        {
            case "Silent": return "";
            case "Balanced": case "Battery Gaming": return "";
            case "Turbo": return "";
            case "Plugged In": return "";
            case "Max Battery": return "";
            default: return "";
        }
    }

    // Slot of a custom mode by its name in G-Helper, or -1
    public static int FindMode(string name)
    {
        Match m = Regex.Match(Config(), "\"mode_name_(\\d+)\"\\s*:\\s*\"" + Regex.Escape(name) + "\"");
        return m.Success ? int.Parse(m.Groups[1].Value) : -1;
    }

    public static void Hotkey(byte fkey)
    {
        if (fkey == 0) return;
        const uint UP = 2;
        byte[] mods = { 0x11, 0x10, 0x12 }; // Ctrl, Shift, Alt
        foreach (byte m in mods) Native.keybd_event(m, 0, 0, UIntPtr.Zero);
        Native.keybd_event(fkey, 0, 0, UIntPtr.Zero);
        Native.keybd_event(fkey, 0, UP, UIntPtr.Zero);
        Array.Reverse(mods);
        foreach (byte m in mods) Native.keybd_event(m, 0, UP, UIntPtr.Zero);
    }

    public static void Hotkeys(params byte[] keys)
    {
        for (int i = 0; i < keys.Length; i++)
        {
            if (i > 0) Thread.Sleep(400);
            Hotkey(keys[i]);
        }
    }

    // A mode plus a GPU mode; in Ultimate (gpu_mode 2) only the mode, as Standard/Eco from there asks to restart
    public static void ModeAndGpu(int mode, byte gpu)
    {
        if (ConfigInt("gpu_mode", -1) == 2) Hotkeys(ModeKey(mode));
        else Hotkeys(ModeKey(mode), gpu);
    }

    // Sets the primary display to 60 Hz at its current resolution, if it supports it
    public static void Set60Hz()
    {
        Native.DEVMODE cur = NewDevMode();
        if (!Native.EnumDisplaySettings(null, -1, ref cur) || cur.dmDisplayFrequency == 60) return;
        Native.DEVMODE dm = NewDevMode();
        for (int i = 0; Native.EnumDisplaySettings(null, i, ref dm); i++)
        {
            if (dm.dmPelsWidth == cur.dmPelsWidth && dm.dmPelsHeight == cur.dmPelsHeight &&
                dm.dmBitsPerPel == cur.dmBitsPerPel && dm.dmDisplayFrequency == 60)
            {
                cur.dmDisplayFrequency = 60;
                cur.dmFields = 0x400000; // DM_DISPLAYFREQUENCY
                Native.ChangeDisplaySettingsEx(null, ref cur, IntPtr.Zero, 1, IntPtr.Zero);
                return;
            }
        }
    }

    static Native.DEVMODE NewDevMode()
    {
        var d = new Native.DEVMODE { dmDeviceName = "", dmFormName = "" };
        d.dmSize = (short)Marshal.SizeOf(typeof(Native.DEVMODE));
        return d;
    }
}

// Charge limit holds (trip / calibration) and battery health.
// G-Helper re-applies its own limit at startup and whenever the power source changes,
// so while a hold is active the 100% limit is re-applied after those moments.
static class Power
{
    public static int SavedLimit()
    {
        int l = GHelper.ConfigInt("charge_limit", 80);
        return l < 40 || l > 100 ? 80 : l;
    }

    public static bool TripActive { get { return State.Get("trip_start") != null; } }
    public static int CalibStep { get { return (int)State.Long("calib_step"); } }
    public static bool Held { get { return TripActive || CalibStep > 0; } }

    public static void Reapply() { if (Held) Atk.SetChargeLimit(100); }
    public static void Release() { if (!Held) Atk.SetChargeLimit(SavedLimit()); }

    static bool fetchingDesign;
    static DateTime designRetryAt;
    static int designFailures;

    // Design capacity (mWh), read once from Windows' battery report in the background and remembered.
    // Never blocks: 0 until known. A failed read is retried later (1 h, 2 h, 4 h...).
    static double DesignMwh()
    {
        long d = State.Long("design_mwh");
        if (d > 0 || fetchingDesign || DateTime.UtcNow < designRetryAt) return d;
        fetchingDesign = true;
        Bg.Run(() =>
        {
            long found = 0;
            string xml = Path.Combine(Path.GetTempPath(), "modepicker-battery-" + Path.GetRandomFileName() + ".xml"); // (a fresh name: nothing can be planted there for admin powercfg to write through)
            if (Bg.Tool("powercfg.exe", "/batteryreport /xml /output \"" + xml + "\"", 15000) != null)
            {
                try
                {
                    Match m = Regex.Match(File.ReadAllText(xml), "<DesignCapacity>(\\d+)</DesignCapacity>");
                    if (m.Success) long.TryParse(m.Groups[1].Value, out found);
                    File.Delete(xml);
                }
                catch { }
            }
            Bg.Post(() =>
            {
                fetchingDesign = false;
                if (found > 0) State.Set("design_mwh", found);
                else designRetryAt = DateTime.UtcNow.AddHours(Math.Pow(2, Math.Min(designFailures++, 5)));
            });
        });
        return State.Long("design_mwh");
    }

    // Full-charge capacity as % of design, or -1
    public static int Health()
    {
        double design = DesignMwh();
        uint full = Native.Battery().MaxCapacity;
        return design > 0 && full > 0 ? (int)Math.Round(full * 100.0 / design) : -1;
    }
}

// One stretch on battery, from unplug to plug-in
static class Session
{
    public static bool Running { get { return State.Get("session_start") != null; } }

    public static void Start()
    {
        State.Set("session_start", DateTime.UtcNow.Ticks);
        State.Set("session_mwh", Native.Battery().RemainingCapacity);
        State.Set("session_pct", Native.Percent());
    }

    public static void Discard() { State.Set("session_start", null); }

    // Ends the session; returns stats (value, label pairs) or null when it was too short to be useful
    public static string[] End()
    {
        DateTime start = State.Time("session_start");
        if (start == DateTime.MinValue) return null;
        double mins = (DateTime.UtcNow - start).TotalMinutes;
        double usedMwh = State.Long("session_mwh") - (double)Native.Battery().RemainingCapacity;
        int usedPct = (int)State.Long("session_pct") - Native.Percent();
        Discard();
        if (mins < 10 || usedMwh <= 0 || usedPct < 1) return null;
        double watts = usedMwh / 1000.0 / (mins / 60.0);
        var stats = new[] { Duration(mins), "ON BATTERY", usedPct + "%", "BATTERY USED", watts.ToString("0") + " W", "AVG DRAW" };
        State.Set("last_session", stats[0] + " · " + stats[2] + " used · " + stats[4] + " avg");
        return stats;
    }

    public static string Duration(double mins)
    {
        int m = (int)mins;
        return m >= 60 ? (m / 60) + "h " + (m % 60).ToString("00") + "m" : m + "m";
    }
}

class Hog
{
    public string Name, Label, Path;
    public double Cpu;     // % of the whole CPU
    public double Bytes;   // private memory, all its processes together
    public bool Closable;  // a normal windowed app in your session, not part of Windows
    public bool Background; // a normal app in your session with no window (OBS recording, Discord in the tray)
}

// Finds the app using the most CPU between two snapshots
static class Hogs
{
    static readonly HashSet<string> Protected = new HashSet<string>(StringComparer.OrdinalIgnoreCase) {
        "System", "Registry", "Memory Compression", "smss", "csrss", "wininit", "winlogon", "services", "lsass",
        "svchost", "dwm", "explorer", "fontdrvhost", "sihost", "ctfmon", "audiodg", "RuntimeBroker", "SearchHost",
        "StartMenuExperienceHost", "ShellExperienceHost", "TextInputHost", "GHelper", "ModePicker" };

    // Total CPU milliseconds per process name
    public static Dictionary<string, double> Snapshot()
    {
        var d = new Dictionary<string, double>(StringComparer.OrdinalIgnoreCase);
        foreach (Process p in Process.GetProcesses())
        {
            try
            {
                if (p.Id == 0) continue; // Idle
                double ms = p.TotalProcessorTime.TotalMilliseconds, old;
                d.TryGetValue(p.ProcessName, out old);
                d[p.ProcessName] = old + ms;
            }
            catch { }
            finally { p.Dispose(); }
        }
        return d;
    }

    // total = % of the whole CPU in use over the interval
    public static Hog Top(Dictionary<string, double> before, Dictionary<string, double> after, double seconds, out double total)
    {
        double capacity = seconds * 1000 * Environment.ProcessorCount, sum = 0, bestMs = 0;
        string best = null;
        foreach (var kv in after)
        {
            double was;
            before.TryGetValue(kv.Key, out was);
            double ms = Math.Max(0, kv.Value - was);
            sum += ms;
            if (ms > bestMs) { best = kv.Key; bestMs = ms; }
        }
        total = sum / capacity * 100;
        if (best == null) return null;

        Hog hog = Describe(best);
        hog.Cpu = bestMs / capacity * 100;
        return hog;
    }

    public static bool IsProtected(string name) { return Protected.Contains(name); }

    // Friendly name ("Google Chrome"), exe path and whether it's safe to offer closing it
    public static Hog Describe(string name)
    {
        var hog = new Hog { Name = name, Label = name };
        foreach (Process p in Process.GetProcessesByName(name))
        {
            try
            {
                // Only apps with a window: tray apps (OBS recording, Discord) can't ask to save, so closing would kill them
                if (p.SessionId != 0 && !Protected.Contains(name)) { if (p.MainWindowHandle != IntPtr.Zero) hog.Closable = true; else hog.Background = true; }
                if (hog.Path == null)
                {
                    ProcessModule main = p.MainModule;
                    hog.Path = main.FileName;
                    string desc = main.FileVersionInfo.FileDescription;
                    if (!string.IsNullOrWhiteSpace(desc)) hog.Label = desc.Trim();
                }
            }
            catch { }
            finally { p.Dispose(); }
        }
        return hog;
    }

    // Closable apps using the most memory, biggest first
    public static List<Hog> ByMemory(int max)
    {
        var bytes = new Dictionary<string, double>(StringComparer.OrdinalIgnoreCase);
        foreach (Process p in Process.GetProcesses())
        {
            try
            {
                if (p.SessionId == 0 || Protected.Contains(p.ProcessName)) continue;
                double old;
                bytes.TryGetValue(p.ProcessName, out old);
                bytes[p.ProcessName] = old + p.PrivateMemorySize64;
            }
            catch { }
            finally { p.Dispose(); }
        }
        var names = new List<string>(bytes.Keys);
        names.Sort((a, b) => bytes[b].CompareTo(bytes[a]));
        var hogs = new List<Hog>();
        foreach (string n in names)
        {
            if (hogs.Count == max) break;
            Hog h = Describe(n);
            h.Bytes = bytes[n];
            if (h.Closable) hogs.Add(h);
        }
        return hogs;
    }

    // Asks the app's windows to close (it can still ask to save); never ends it
    public static void Close(string name)
    {
        foreach (Process p in Process.GetProcessesByName(name))
        {
            try { if (p.MainWindowHandle != IntPtr.Zero) p.CloseMainWindow(); } catch { }
            p.Dispose();
        }
    }
}

// Finds everyday apps keeping the RTX 4070 awake, from Windows' per-process GPU memory counters.
// Reading the counters doesn't wake the GPU; in Eco mode the RTX 4070 is off and nothing shows up.
static class GpuWatch
{
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)] static extern int PdhGetRawCounterArray(IntPtr counter, ref uint size, out uint count, IntPtr items);

    const string PrefsKey = @"HKEY_CURRENT_USER\Software\Microsoft\DirectX\UserGpuPreferences";
    static IntPtr query, counter;
    static bool noCounter; // the GPU memory counter couldn't be opened
    static readonly Dictionary<string, int> seen = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
    static readonly Dictionary<string, DateTime> snoozed = new Dictionary<string, DateTime>(StringComparer.OrdinalIgnoreCase);
    static readonly HashSet<string> ruledOut = new HashSet<string>(StringComparer.OrdinalIgnoreCase); // games, or apps that already have a GPU choice
    static string nvidiaLuid;
    static HashSet<string> otherLuids;
    static DateTime adaptersReadAt;

    // Windows, NVIDIA's own helpers, and things that can't be moved
    static readonly HashSet<string> Skip = new HashSet<string>(StringComparer.OrdinalIgnoreCase) {
        "System", "Registry", "dwm", "csrss", "audiodg", "explorer", "nvcontainer", "NVDisplay.Container",
        "NVIDIA Overlay", "NVIDIA Share", "NVIDIA app", "nvsphelper64", "GHelper", "ModePicker" };
    static readonly string[] GameFolders = {
        "\\Epic Games\\", "\\steamapps\\", "\\XboxGames\\", "\\Riot Games\\", "\\EA Games\\", "\\Ubisoft Game Launcher\\games\\" };

    // Adapter LUIDs from the registry, as in the counter names ("0x00000000_0x00014E98"); re-read every 5 minutes
    static void ReadAdapters()
    {
        if (otherLuids != null && DateTime.UtcNow - adaptersReadAt < TimeSpan.FromMinutes(5)) return;
        var others = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        string nvidia = null;
        try
        {
            using (RegistryKey dx = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\DirectX"))
                foreach (string sub in dx.GetSubKeyNames())
                    using (RegistryKey k = dx.OpenSubKey(sub))
                    {
                        object vendor = k.GetValue("VendorId"), luid = k.GetValue("AdapterLuid");
                        if (!(vendor is int) || !(luid is long) || (long)luid == 0) continue;
                        long l = (long)luid;
                        string id = string.Format("0x{0:X8}_0x{1:X8}", (uint)(l >> 32), (uint)(l & 0xFFFFFFFF));
                        if ((int)vendor == 0x10DE) nvidia = id; else others.Add(id);
                    }
        }
        catch { }
        nvidiaLuid = nvidia;
        otherLuids = others;
        adaptersReadAt = DateTime.UtcNow;
    }

    // Processes holding memory on the RTX 4070. If the registry's adapter info looks out of date
    // (none of its other adapters appear in the counters), returns nothing rather than guessing.
    static List<int> Pids()
    {
        var pids = new List<int>();
        if (noCounter) return pids;
        if (query == IntPtr.Zero &&
            (Native.PdhOpenQuery(null, IntPtr.Zero, out query) != 0 ||
             Native.PdhAddEnglishCounter(query, "\\GPU Process Memory(*)\\Dedicated Usage", IntPtr.Zero, out counter) != 0))
        {
            if (query != IntPtr.Zero) Native.PdhCloseQuery(query);
            query = IntPtr.Zero;
            noCounter = true; // shortcut: not retried every minute; a counter that appears later (new driver) is seen after a restart
            return pids;
        }
        if (Native.PdhCollectQueryData(query) != 0) return pids;
        uint size = 0, count;
        PdhGetRawCounterArray(counter, ref size, out count, IntPtr.Zero);
        if (size == 0) return pids;
        IntPtr buf = Marshal.AllocHGlobal((int)size);
        try
        {
            if (PdhGetRawCounterArray(counter, ref size, out count, buf) != 0) return pids;
            ReadAdapters();
            var users = new List<KeyValuePair<int, string>>(); // pid, adapter
            var present = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            // PDH_RAW_COUNTER_ITEM: name pointer, then PDH_RAW_COUNTER (FirstValue at +16); 48 bytes each
            for (int i = 0; i < count; i++)
            {
                IntPtr item = new IntPtr(buf.ToInt64() + i * 48);
                Match m = Regex.Match(Marshal.PtrToStringUni(Marshal.ReadIntPtr(item)) ?? "", "^pid_(\\d+)_luid_(0x[0-9a-fA-F]+_0x[0-9a-fA-F]+)");
                if (!m.Success) continue;
                present.Add(m.Groups[2].Value);
                if (Marshal.ReadInt64(item, 24) > 0) users.Add(new KeyValuePair<int, string>(int.Parse(m.Groups[1].Value), m.Groups[2].Value));
            }
            bool known = nvidiaLuid != null && present.Contains(nvidiaLuid);
            bool othersCurrent = otherLuids.Overlaps(present);
            if (!known && !othersCurrent) { otherLuids = null; return pids; } // stale: re-read next time
            foreach (var u in users)
            {
                bool onNvidia = known ? string.Equals(u.Value, nvidiaLuid, StringComparison.OrdinalIgnoreCase)
                                      : !otherLuids.Contains(u.Value) && u.Value != "0x00000000_0x00000000";
                if (onNvidia) pids.Add(u.Key);
            }
        }
        finally { Marshal.FreeHGlobal(buf); }
        return pids;
    }

    static string Preference(string path)
    {
        return Registry.GetValue(PrefsKey, path, null) as string;
    }

    // An app that has kept the RTX 4070 awake for two checks in a row and hasn't been dealt with yet
    public static Hog Find()
    {
        List<int> pids = Pids();
        var now = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (pids.Count > 0)
        {
            int fullscreen = Native.FullscreenPid();
            var wanted = new HashSet<int>(pids);
            foreach (Process p in Process.GetProcesses()) // one snapshot for all of them
            {
                try
                {
                    if (wanted.Contains(p.Id) && p.SessionId != 0 && p.Id != fullscreen && !Skip.Contains(p.ProcessName)) now.Add(p.ProcessName);
                }
                catch { }
                finally { p.Dispose(); }
            }
        }
        foreach (string gone in new List<string>(seen.Keys)) if (!now.Contains(gone)) seen.Remove(gone);

        string ignored = ";" + (State.Get("gpu_ignore") ?? "") + ";";
        foreach (string name in now)
        {
            int n;
            seen.TryGetValue(name, out n);
            seen[name] = ++n;
            DateTime until;
            if (n < 2 || ruledOut.Contains(name) || ignored.IndexOf(";" + name + ";", StringComparison.OrdinalIgnoreCase) >= 0 ||
                (snoozed.TryGetValue(name, out until) && DateTime.UtcNow < until)) continue;
            Hog hog = Hogs.Describe(name);
            if (hog.Path == null) continue;
            bool game = Preference(hog.Path) != null; // already has a GPU choice
            foreach (string folder in GameFolders) if (hog.Path.IndexOf(folder, StringComparison.OrdinalIgnoreCase) >= 0) game = true;
            if (game) { ruledOut.Add(name); continue; }
            return hog;
        }
        return null;
    }

    // Don't bring it up again for a few hours (popup ignored)
    public static void Snooze(string name) { snoozed[name] = DateTime.UtcNow.AddHours(3); }

    // Same as Settings > Display > Graphics > "Power saving"; applies the next time the app starts
    public static void UseIntegrated(string path)
    {
        try { Registry.SetValue(PrefsKey, path, "GpuPreference=1;"); } catch (Exception e) { Log.Write(e); }
    }

    public static void Ignore(string name)
    {
        string list = State.Get("gpu_ignore");
        State.Set("gpu_ignore", string.IsNullOrEmpty(list) ? name : list + ";" + name);
    }
}

// "Stay awake until downloads finish": keeps Windows from sleeping while the network or disk is busy,
// and reports when everything has been quiet for 5 minutes
static class Downloads
{
    [DllImport("kernel32.dll")] static extern uint SetThreadExecutionState(uint flags);
    [DllImport("pdh.dll")] static extern int PdhGetFormattedCounterValue(IntPtr counter, uint format, IntPtr type, out PdhValue value);

    [StructLayout(LayoutKind.Explicit)]
    struct PdhValue { [FieldOffset(0)] public uint Status; [FieldOffset(8)] public double Value; }

    const uint Continuous = 0x80000000, SystemRequired = 0x1;
    static IntPtr query, diskWrites;
    static long lastNet;
    static DateTime lastAt, startedAt;
    static bool sawActivity;
    static int quietChecks;

    public static bool On { get; private set; }
    public static double NetMBps { get; private set; }

    public static void Start()
    {
        On = true;
        startedAt = lastAt = DateTime.UtcNow;
        sawActivity = false;
        quietChecks = 0;
        NetMBps = 0;
        lastNet = NetBytes();
        if (query == IntPtr.Zero && (Native.PdhOpenQuery(null, IntPtr.Zero, out query) != 0 ||
            Native.PdhAddEnglishCounter(query, "\\PhysicalDisk(_Total)\\Disk Write Bytes/sec", IntPtr.Zero, out diskWrites) != 0))
        {
            if (query != IntPtr.Zero) Native.PdhCloseQuery(query); // (opened, but the counter couldn't be added)
            query = IntPtr.Zero;
        }
        if (query != IntPtr.Zero) Native.PdhCollectQueryData(query);
        SetThreadExecutionState(Continuous | SystemRequired); // the screen can still turn off
    }

    public static void Stop()
    {
        On = false;
        SetThreadExecutionState(Continuous);
    }

    static long NetBytes()
    {
        long sum = 0;
        try
        {
            foreach (System.Net.NetworkInformation.NetworkInterface n in System.Net.NetworkInformation.NetworkInterface.GetAllNetworkInterfaces())
                if (n.OperationalStatus == System.Net.NetworkInformation.OperationalStatus.Up &&
                    n.NetworkInterfaceType != System.Net.NetworkInformation.NetworkInterfaceType.Loopback &&
                    n.NetworkInterfaceType != System.Net.NetworkInformation.NetworkInterfaceType.Tunnel)
                    sum += n.GetIPStatistics().BytesReceived;
        }
        catch { }
        return sum;
    }

    // Disk writes since the last call, MB/s (game installs unpack after downloading)
    static double DiskMBps()
    {
        PdhValue v;
        if (query == IntPtr.Zero || Native.PdhCollectQueryData(query) != 0 ||
            PdhGetFormattedCounterValue(diskWrites, 0x200, IntPtr.Zero, out v) != 0) return 0; // PDH_FMT_DOUBLE
        return v.Value / 1048576;
    }

    // Called every 30 s while on; true once downloads look finished
    public static bool Finished()
    {
        if (!On) return false;
        DateTime now = DateTime.UtcNow;
        long net = NetBytes();
        double secs = (now - lastAt).TotalSeconds;
        NetMBps = secs > 0 ? Math.Max(0, net - lastNet) / secs / 1048576 : 0;
        lastNet = net;
        lastAt = now;
        bool busy = NetMBps > 0.25 || DiskMBps() > 4;
        if (busy) { sawActivity = true; quietChecks = 0; }
        else quietChecks++;
        // Quiet for 5 minutes after a download, or nothing started within 30 minutes
        return (sawActivity && quietChecks >= 10) || (!sawActivity && now - startedAt > TimeSpan.FromMinutes(30));
    }
}

// Driver/DirectX shader caches. Stale caches after a GPU driver update are a common cause of stutter;
// games rebuild them as they run. Fortnite's own Saved folder (settings, downloaded content) is left alone.
static class Shaders
{
    static string[] Folders()
    {
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string low = Path.Combine(Path.GetDirectoryName(local), "LocalLow");
        return new[] {
            Path.Combine(local, @"NVIDIA\DXCache"), Path.Combine(local, @"NVIDIA\GLCache"),
            Path.Combine(low, @"NVIDIA\PerDriverVersion\DXCache"), Path.Combine(low, @"NVIDIA\PerDriverVersion\GLCache"),
            Path.Combine(local, "D3DSCache"),
            Path.Combine(local, @"AMD\DxCache"), Path.Combine(local, @"AMD\DxcCache"), Path.Combine(local, @"AMD\VkCache") };
    }


    public static double Bytes()
    {
        double sum = 0;
        foreach (string folder in Folders()) sum += Optimizer.FolderBytes(folder);
        return sum;
    }

    // Deletes what it can (files in use are skipped); returns bytes freed
    // (never follows folder links out of a cache folder: this runs as admin)
    public static double Clear()
    {
        double freed = 0;
        foreach (string folder in Folders()) freed += Optimizer.CleanTree(folder, DateTime.MaxValue);
        return freed;
    }

    public static bool GameRunning()
    {
        Process[] ps = Process.GetProcessesByName("FortniteClient-Win64-Shipping");
        foreach (Process p in ps) p.Dispose();
        return ps.Length > 0 || Native.FullscreenApp();
    }

    public static string NvidiaDriver()
    {
        try
        {
            using (RegistryKey cls = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"))
                foreach (string sub in cls.GetSubKeyNames())
                {
                    try
                    {
                        using (RegistryKey k = cls.OpenSubKey(sub))
                            if ("NVIDIA".Equals(k.GetValue("ProviderName"))) return k.GetValue("DriverVersion") as string;
                    }
                    catch { } // "Properties" subkey is locked
                }
        }
        catch { }
        return null;
    }
}

// ---- Core Audio (default speakers/headphones) ----

[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
class MMDeviceEnumeratorCom { }

[ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator
{
    int EnumAudioEndpoints(int flow, int stateMask, out IntPtr devices);
    // PreserveSig: "no output right now" (0x80070490, e.g. while headphones switch over) comes back as a code
    // that Default() turns into null, instead of an exception that ended up in errors.log (11-20)
    [PreserveSig] int GetDefaultAudioEndpoint(int flow, int role, out IMMDevice device);
    int GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IMMDevice device);
    int RegisterEndpointNotificationCallback(IMMNotificationClient client);
    int UnregisterEndpointNotificationCallback(IMMNotificationClient client);
}

[ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice
{
    int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
    int OpenPropertyStore(int access, out IPropertyStore store);
    int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
    int GetState(out int state);
}

[ComImport, Guid("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IPropertyStore
{
    int GetCount(out int count);
    int GetAt(int index, out PropertyKey key);
    int GetValue(ref PropertyKey key, out PropVariant value);
    int SetValue(ref PropertyKey key, ref PropVariant value);
    int Commit();
}

[ComImport, Guid("C02216F6-8C67-4B5B-9D00-D008E73E0064"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioMeterInformation
{
    int GetPeakValue(out float peak);
}

[ComImport, Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioEndpointVolume
{
    int RegisterControlChangeNotify(IntPtr notify);
    int UnregisterControlChangeNotify(IntPtr notify);
    int GetChannelCount(out int count);
    int SetMasterVolumeLevel(float db, ref Guid context);
    int SetMasterVolumeLevelScalar(float level, ref Guid context);
    int GetMasterVolumeLevel(out float db);
    int GetMasterVolumeLevelScalar(out float level);
    int SetChannelVolumeLevel(int channel, float db, ref Guid context);
    int SetChannelVolumeLevelScalar(int channel, float level, ref Guid context);
    int GetChannelVolumeLevel(int channel, out float db);
    int GetChannelVolumeLevelScalar(int channel, out float level);
    int SetMute([MarshalAs(UnmanagedType.Bool)] bool mute, ref Guid context);
    int GetMute([MarshalAs(UnmanagedType.Bool)] out bool mute);
}

[ComImport, Guid("7991EEC9-7E89-4D85-8390-6C703CEC60C0"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IMMNotificationClient
{
    void OnDeviceStateChanged([MarshalAs(UnmanagedType.LPWStr)] string id, int state);
    void OnDeviceAdded([MarshalAs(UnmanagedType.LPWStr)] string id);
    void OnDeviceRemoved([MarshalAs(UnmanagedType.LPWStr)] string id);
    void OnDefaultDeviceChanged(int flow, int role, [MarshalAs(UnmanagedType.LPWStr)] string id);
    void OnPropertyValueChanged([MarshalAs(UnmanagedType.LPWStr)] string id, PropertyKey key);
}

[StructLayout(LayoutKind.Sequential)]
public struct PropertyKey { public Guid Fmtid; public int Pid; }

[StructLayout(LayoutKind.Explicit, Size = 24)]
struct PropVariant { [FieldOffset(0)] public short Vt; [FieldOffset(8)] public uint UInt; [FieldOffset(8)] public IntPtr Ptr; }

[ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioSessionManager2
{
    int GetAudioSessionControl(IntPtr sessionGuid, int flags, out IntPtr control);
    int GetSimpleAudioVolume(IntPtr sessionGuid, int flags, out IntPtr volume);
    int GetSessionEnumerator(out IAudioSessionEnumerator sessions);
}

[ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioSessionEnumerator
{
    int GetCount(out int count);
    int GetSession(int index, out IAudioSessionControl2 session);
}

// IAudioSessionControl's methods first, then IAudioSessionControl2's (unused ones are placeholders that keep the order)
[ComImport, Guid("bfb7ff88-7239-4fc9-8fa2-07c950be9c6d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioSessionControl2
{
    int GetState(out int state);
    int GetDisplayName(out IntPtr name);
    int SetDisplayName(IntPtr name, IntPtr context);
    int GetIconPath(out IntPtr path);
    int SetIconPath(IntPtr path, IntPtr context);
    int GetGroupingParam(out Guid grouping);
    int SetGroupingParam(IntPtr grouping, IntPtr context);
    int RegisterAudioSessionNotification(IntPtr client);
    int UnregisterAudioSessionNotification(IntPtr client);
    int GetSessionIdentifier(out IntPtr id);
    int GetSessionInstanceIdentifier(out IntPtr id);
    int GetProcessId(out uint pid);
    [PreserveSig] int IsSystemSoundsSession(); // S_OK = system sounds, S_FALSE = an app
}

[ComImport, Guid("87CE5498-68D6-44E5-9215-6F0B1B2FC87A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface ISimpleAudioVolume
{
    int SetMasterVolume(float level, ref Guid context);
    int GetMasterVolume(out float level);
    int SetMute([MarshalAs(UnmanagedType.Bool)] bool mute, ref Guid context);
    int GetMute([MarshalAs(UnmanagedType.Bool)] out bool mute);
}

// One app in the volume mixer: all of its audio sessions (Chrome has several) move together
class AppVolume
{
    public string Name;
    public readonly List<ISimpleAudioVolume> Sessions = new List<ISimpleAudioVolume>();

    public float Level
    {
        get { float v = 1; try { Sessions[0].GetMasterVolume(out v); } catch { } return v; }
        set { Guid ctx = Guid.Empty; foreach (ISimpleAudioVolume s in Sessions) try { s.SetMasterVolume(value, ref ctx); } catch { } }
    }
}

// Called by Windows on its own thread when the default output changes
public class AudioNotify : IMMNotificationClient
{
    readonly Action changed;
    public AudioNotify(Action changed) { this.changed = changed; }
    public void OnDefaultDeviceChanged(int flow, int role, string id) { if (flow == 0 && role == 1) changed(); } // render, multimedia
    public void OnDeviceStateChanged(string id, int state) { }
    public void OnDeviceAdded(string id) { }
    public void OnDeviceRemoved(string id) { }
    public void OnPropertyValueChanged(string id, PropertyKey key) { }
}

static class Audio
{
    static readonly Guid MeterId = new Guid("C02216F6-8C67-4B5B-9D00-D008E73E0064");
    static readonly Guid VolumeId = new Guid("5CDF2C82-841E-4546-9722-0CF74078229A");
    static PropertyKey FormFactor = new PropertyKey { Fmtid = new Guid("1da5d803-d492-4edd-8c23-e0c0ffee7f0e"), Pid = 0 };
    static IMMDeviceEnumerator devices;
    static AudioNotify notify;
    static bool lastHeadphones;
    public static event Action<bool> OutputChanged; // true if the previous output was headphones

    static IMMDevice Default()
    {
        if (devices == null) devices = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
        IMMDevice d;
        return devices.GetDefaultAudioEndpoint(0, 1, out d) == 0 ? d : null;
    }

    // Hands a Windows audio object back straight away instead of waiting for garbage collection
    static void Free(object o)
    {
        try { if (o != null && Marshal.IsComObject(o)) Marshal.ReleaseComObject(o); } catch { }
    }

    // Headphones or a headset (wired or Bluetooth) rather than the laptop speakers or a screen
    public static bool Headphones()
    {
        IMMDevice d = null;
        IPropertyStore store = null;
        try
        {
            PropVariant v;
            d = Default();
            if (d == null || d.OpenPropertyStore(0, out store) != 0 || store.GetValue(ref FormFactor, out v) != 0) return false;
            return v.UInt == 3 || v.UInt == 5;
        }
        catch { return false; }
        finally { Free(store); Free(d); }
    }

    static T Activate<T>(Guid iid) where T : class
    {
        IMMDevice d = Default();
        try
        {
            object o;
            return d != null && d.Activate(ref iid, 0x17, IntPtr.Zero, out o) == 0 ? o as T : null;
        }
        finally { Free(d); }
    }

    // Is anything audible playing? Samples the output level for about 0.3 s
    public static bool Playing()
    {
        IAudioMeterInformation meter = null;
        try
        {
            meter = Activate<IAudioMeterInformation>(MeterId);
            for (int i = 0; meter != null && i < 6; i++)
            {
                float peak;
                meter.GetPeakValue(out peak);
                if (peak > 0.02f) return true;
                Thread.Sleep(50);
            }
        }
        catch { }
        finally { Free(meter); }
        return false;
    }

    public static bool Muted
    {
        get
        {
            IAudioEndpointVolume v = null;
            try
            {
                bool m;
                v = Activate<IAudioEndpointVolume>(VolumeId);
                return v != null && v.GetMute(out m) == 0 && m;
            }
            catch { return false; }
            finally { Free(v); }
        }
        set
        {
            IAudioEndpointVolume v = null;
            try
            {
                Guid context = Guid.Empty;
                v = Activate<IAudioEndpointVolume>(VolumeId);
                if (v != null) v.SetMute(value, ref context);
            }
            catch { }
            finally { Free(v); }
        }
    }

    public static void StopWatching()
    {
        try { if (notify != null) devices.UnregisterEndpointNotificationCallback(notify); } catch { }
    }

    [DllImport("ole32.dll")] static extern int PropVariantClear(ref PropVariant pv);
    static PropertyKey FriendlyName = new PropertyKey { Fmtid = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"), Pid = 14 };
    static readonly Guid SessionManagerId = new Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F");

    // The current output's name, e.g. "Speakers (Realtek(R) Audio)"
    public static string OutputName()
    {
        IMMDevice d = null;
        IPropertyStore store = null;
        try
        {
            PropVariant v;
            d = Default();
            if (d == null || d.OpenPropertyStore(0, out store) != 0 || store.GetValue(ref FriendlyName, out v) != 0) return null;
            string name = v.Vt == 31 ? Marshal.PtrToStringUni(v.Ptr) : null; // VT_LPWSTR
            PropVariantClear(ref v);
            return name;
        }
        catch { return null; }
        finally { Free(store); Free(d); }
    }

    // Overall output volume, 0..1
    public static float Master
    {
        get
        {
            IAudioEndpointVolume v = null;
            try { float level = 0; v = Activate<IAudioEndpointVolume>(VolumeId); if (v != null) v.GetMasterVolumeLevelScalar(out level); return level; }
            catch { return 0; }
            finally { Free(v); }
        }
        set
        {
            IAudioEndpointVolume v = null;
            try { Guid ctx = Guid.Empty; v = Activate<IAudioEndpointVolume>(VolumeId); if (v != null) v.SetMasterVolumeLevelScalar(Math.Max(0, Math.Min(1, value)), ref ctx); }
            catch { }
            finally { Free(v); }
        }
    }

    // Sessions found by the last Apps() call, usable or not (Windows can refuse access to their volume)
    public static int SessionsSeen;

    // Apps with sound on the current output (grouped by app). Call Release when done with them.
    public static List<AppVolume> Apps()
    {
        SessionsSeen = 0;
        var list = new List<AppVolume>();
        var byName = new Dictionary<string, AppVolume>(StringComparer.OrdinalIgnoreCase);
        IAudioSessionManager2 manager = null;
        IAudioSessionEnumerator sessions = null;
        try
        {
            manager = Activate<IAudioSessionManager2>(SessionManagerId);
            if (manager == null) return list;
            manager.GetSessionEnumerator(out sessions);
            int count;
            sessions.GetCount(out count);
            for (int i = 0; i < count; i++)
            {
                IAudioSessionControl2 s;
                sessions.GetSession(i, out s);
                int state;
                s.GetState(out state);
                string name = null;
                if (state != 2) // not expired
                {
                    SessionsSeen++;
                    if (s.IsSystemSoundsSession() == 0) name = "System sounds";
                    else { uint pid; s.GetProcessId(out pid); name = AppName((int)pid); }
                }
                var volume = name == null ? null : s as ISimpleAudioVolume; // same object, another view of it
                if (volume == null) { Free(s); continue; }
                AppVolume app;
                if (!byName.TryGetValue(name, out app)) { app = new AppVolume { Name = name }; byName[name] = app; list.Add(app); }
                app.Sessions.Add(volume);
            }
        }
        catch (Exception e) { Log.Write(e); }
        finally { Free(sessions); Free(manager); }
        return list;
    }

    public static void Release(List<AppVolume> apps)
    {
        if (apps == null) return;
        foreach (AppVolume a in apps) foreach (ISimpleAudioVolume s in a.Sessions) Free(s);
        apps.Clear();
    }

    static string AppName(int pid)
    {
        try
        {
            using (Process p = Process.GetProcessById(pid))
            {
                string name = p.ProcessName;
                try
                {
                    string desc = p.MainModule.FileVersionInfo.FileDescription;
                    if (!string.IsNullOrWhiteSpace(desc)) name = desc.Trim();
                }
                catch { }
                return name;
            }
        }
        catch { return null; }
    }

    public static void PlayPause()
    {
        Native.keybd_event(0xB3, 0, 1, UIntPtr.Zero); // VK_MEDIA_PLAY_PAUSE, extended key
        Native.keybd_event(0xB3, 0, 3, UIntPtr.Zero);
    }

    // Restarts Windows' audio services, and the Realtek device if no output comes back (needs admin, which
    // ModePicker has). Fixes crackling or distorted sound and the red X on the speaker icon, usually after sleep.
    // Returns the working output's name, or null if there's still none. Call Watch() again afterwards.
    public static string Fix()
    {
        StopWatching();
        Forget();
        Bg.Tool("net.exe", "stop AudioEndpointBuilder /y", 30000); // also stops Windows Audio, which depends on it
        Bg.Tool("net.exe", "start AudioEndpointBuilder", 30000);
        Bg.Tool("net.exe", "start Audiosrv", 30000);
        Bg.Tool("net.exe", "stop RtkAudioUniversalService", 20000);
        Bg.Tool("net.exe", "start RtkAudioUniversalService", 20000);
        string output = WaitForOutput(10);
        if (output == null)
        {
            Match m = Regex.Match(Bg.Tool("pnputil.exe", "/enum-devices /class Media /connected", 15000) ?? "",
                @"Instance ID:\s*(HDAUDIO\\FUNC_01&VEN_10EC\S*)", RegexOptions.IgnoreCase);
            if (m.Success) Bg.Tool("pnputil.exe", "/restart-device \"" + m.Groups[1].Value + "\"", 30000);
            output = WaitForOutput(15);
        }
        Forget();
        return output;
    }

    // The device list belongs to the audio service; after a restart a fresh one is needed
    static void Forget()
    {
        Free(devices);
        devices = null;
    }

    static string WaitForOutput(int seconds)
    {
        for (int i = 0; i < seconds; i++)
        {
            Thread.Sleep(1000);
            Forget();
            string name = OutputName();
            if (name != null) return name;
        }
        return null;
    }

    // Raises OutputChanged on the UI thread
    public static void Watch()
    {
        try
        {
            lastHeadphones = Headphones();
            notify = new AudioNotify(() => Bg.Post(() =>
            {
                bool was = lastHeadphones;
                lastHeadphones = Headphones();
                if (OutputChanged != null) OutputChanged(was);
            }));
            devices.RegisterEndpointNotificationCallback(notify);
        }
        catch { }
    }
}

// Battery levels Windows reads from connected Bluetooth devices (the same numbers Settings > Bluetooth shows).
// Windows keeps the last level on a device after it disconnects, so only devices that are present now count.
static class Bluetooth
{
    [StructLayout(LayoutKind.Sequential)]
    struct DevInfo { public int Size; public Guid ClassGuid; public int DevInst; public IntPtr Reserved; }

    [StructLayout(LayoutKind.Sequential)]
    struct PropKey { public Guid Fmtid; public uint Pid; public PropKey(string g, uint pid) { Fmtid = new Guid(g); Pid = pid; } }

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr SetupDiGetClassDevsW(IntPtr classGuid, string enumerator, IntPtr parent, int flags);
    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiEnumDeviceInfo(IntPtr set, int index, ref DevInfo info);
    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiGetDevicePropertyW(IntPtr set, ref DevInfo info, ref PropKey key, out uint type,
        byte[] buffer, int size, out int required, int flags);

    static PropKey BatteryKey = new PropKey("104EA319-6EE2-4701-BD47-8DDBF425BBE5", 2); // DEVPKEY_Bluetooth_Battery, a byte 0..100
    static PropKey NameKey = new PropKey("a45c254e-df1c-4efd-8020-67d146a850e0", 14); // DEVPKEY_Device_FriendlyName

    static List<KeyValuePair<string, int>> cached = new List<KeyValuePair<string, int>>();
    static DateTime cachedAt;

    // Connected devices with a battery level, e.g. ("WH-1000XM5", 80); re-read at most every 30 s
    public static List<KeyValuePair<string, int>> Levels()
    {
        if (DateTime.UtcNow - cachedAt < TimeSpan.FromSeconds(30)) return cached;
        cachedAt = DateTime.UtcNow;
        try { cached = Read(); } catch (Exception e) { Log.Write(e); cached = new List<KeyValuePair<string, int>>(); }
        return cached;
    }

    // Connected Bluetooth devices with a battery level
    public static List<KeyValuePair<string, int>> Read()
    {
        var list = new List<KeyValuePair<string, int>>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        // Classic Bluetooth (headphones report through their Hands-Free node) and Bluetooth LE (Xbox controller)
        foreach (string bus in new[] { "BTHENUM", "BTHLE" })
        {
            IntPtr set = SetupDiGetClassDevsW(IntPtr.Zero, bus, IntPtr.Zero, 0x2 | 0x4); // PRESENT, ALLCLASSES
            if (set == IntPtr.Zero || set == new IntPtr(-1)) continue;
            try
            {
                var info = new DevInfo { Size = Marshal.SizeOf(typeof(DevInfo)) };
                for (int i = 0; SetupDiEnumDeviceInfo(set, i, ref info); i++)
                {
                    uint type;
                    int need;
                    var b = new byte[4];
                    if (!SetupDiGetDevicePropertyW(set, ref info, ref BatteryKey, out type, b, b.Length, out need, 0) || need < 1) continue;
                    int level = b[0];
                    if (level > 100) continue;
                    var nb = new byte[512];
                    string name = SetupDiGetDevicePropertyW(set, ref info, ref NameKey, out type, nb, nb.Length, out need, 0) && need > 2
                        ? Encoding.Unicode.GetString(nb, 0, need - 2) : null;
                    name = Short(name);
                    if (name == null || !seen.Add(name)) continue;
                    list.Add(new KeyValuePair<string, int>(name, level));
                }
            }
            finally { Native.SetupDiDestroyDeviceInfoList(set); }
        }
        return list;
    }

    // "WH-1000XM5 Hands-Free AG" -> "WH-1000XM5", "Xbox Wireless Controller" -> "Controller"
    static string Short(string name)
    {
        if (string.IsNullOrWhiteSpace(name)) return null;
        name = Regex.Replace(name, @"\s+(Hands-Free( AG)?|Avrcp Transport|Stereo)$", "", RegexOptions.IgnoreCase).Trim();
        if (Regex.IsMatch(name, @"controller|gamepad", RegexOptions.IgnoreCase)) return "Controller";
        return name.Length > 16 ? name.Substring(0, 16).Trim() : name;
    }
}

// On/off switches for this app's own alerts (Settings > Alerts)
static class Feature
{
    public static bool On(string key) { return On(key, true); }
    public static bool On(string key, bool byDefault)
    {
        string v = State.Get("feature_" + key);
        return v == null ? byDefault : v == "1";
    }
    public static void Set(string key, bool on) { State.Set("feature_" + key, on ? "1" : "0"); }
}

// Windows settings worth changing on this laptop (Settings > System). Each one reads the live value.
static class Tweaks
{
    [DllImport("user32.dll")] static extern bool SystemParametersInfo(uint action, uint param, int[] data, uint winIni);

    const string GameDvr = @"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\GameDVR";
    const string GameStore = @"HKEY_CURRENT_USER\System\GameConfigStore";
    const string DxPrefs = @"HKEY_CURRENT_USER\Software\Microsoft\DirectX\UserGpuPreferences";
    const string Personalize = @"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

    static int Dword(string key, string name, int fallback)
    {
        object v = Registry.GetValue(key, name, null);
        return v is int ? (int)v : fallback;
    }

    // Xbox Game Bar capture (you already get clips from NVIDIA)
    public static bool GameBarRecordingOff
    {
        get { return Dword(GameStore, "GameDVR_Enabled", 1) == 0; }
        set
        {
            Registry.SetValue(GameStore, "GameDVR_Enabled", value ? 0 : 1, RegistryValueKind.DWord);
            Registry.SetValue(GameDvr, "AppCaptureEnabled", value ? 0 : 1, RegistryValueKind.DWord);
        }
    }

    // "Optimizations for windowed games": lower latency in borderless/windowed games
    public static bool WindowedGames
    {
        get { return ((Registry.GetValue(DxPrefs, "DirectXUserGlobalSettings", null) as string) ?? "").Contains("SwapEffectUpgradeEnable=1;"); }
        set
        {
            string s = (Registry.GetValue(DxPrefs, "DirectXUserGlobalSettings", null) as string) ?? "";
            s = Regex.Replace(s, "SwapEffectUpgradeEnable=\\d;", "") + "SwapEffectUpgradeEnable=" + (value ? 1 : 0) + ";";
            Registry.SetValue(DxPrefs, "DirectXUserGlobalSettings", s);
        }
    }

    // "Enhance pointer precision" off = mouse moves the same distance however fast you flick
    public static bool MouseAccelOff
    {
        get { var m = new int[3]; SystemParametersInfo(3, 0, m, 0); return m[2] == 0; } // SPI_GETMOUSE
        set { SystemParametersInfo(4, 0, value ? new[] { 0, 0, 0 } : new[] { 6, 10, 1 }, 3); } // SPI_SETMOUSE, save + broadcast
    }

    public static bool TransparencyOff
    {
        get { return Dword(Personalize, "EnableTransparency", 1) == 0; }
        set
        {
            Registry.SetValue(Personalize, "EnableTransparency", value ? 0 : 1, RegistryValueKind.DWord);
            IntPtr r;
            Native.SendMessageTimeout((IntPtr)0xFFFF, 0x1A, IntPtr.Zero, "ImmersiveColorSet", 2, 1000, out r); // WM_SETTINGCHANGE
        }
    }

    static string Powercfg(string args)
    {
        return Bg.Tool("powercfg.exe", args, 5000) ?? "";
    }

    [DllImport("shell32.dll")] static extern uint SHAppBarMessage(uint message, ref AppBarData data);

    [StructLayout(LayoutKind.Sequential)]
    struct AppBarData { public int Size; public IntPtr Hwnd; public uint CallbackMessage, Edge; public Native.RECT Rect; public IntPtr LParam; }

    // OLED care: the taskbar is the most static thing on screen; hidden, it slides up when you point at the bottom edge
    public static bool TaskbarAutoHide
    {
        get
        {
            var d = new AppBarData { Size = Marshal.SizeOf(typeof(AppBarData)) };
            return (SHAppBarMessage(4, ref d) & 1) != 0; // ABM_GETSTATE, ABS_AUTOHIDE
        }
        set
        {
            var d = new AppBarData { Size = Marshal.SizeOf(typeof(AppBarData)), Hwnd = Native.FindWindow("Shell_TrayWnd", null), LParam = (IntPtr)(value ? 1 : 2) };
            SHAppBarMessage(10, ref d); // ABM_SETSTATE: auto-hide, or always on top
        }
    }

    const string VideoGroup = "7516b95f-f776-4464-8c53-06167f40cc99", LockTimeout = "8ec4b3a5-6868-48c2-be75-4f3044be88a7";

    // Seconds before the screen turns off while locked (a hidden Windows power setting; Windows' default is 60)
    static int LockScreenSeconds()
    {
        try
        {
            string scheme = Registry.GetValue(@"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes", "ActivePowerScheme", null) as string;
            object v = Registry.GetValue(@"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\" + scheme + "\\" + VideoGroup + "\\" + LockTimeout, "DCSettingIndex", null);
            if (v == null) v = Registry.GetValue(@"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Power\PowerSettings\" + VideoGroup + "\\" + LockTimeout + "\\DefaultPowerSchemeValues\\" + scheme, "DCSettingIndex", 60);
            return v is int ? (int)v : 60;
        }
        catch { return 60; }
    }

    static int lockOff = -1; // the value powercfg is writing in the background, so the switch shows it right away
    // One powercfg write at a time, each with the switch's latest position: two quick clicks can't land out of order
    static readonly object powerGate = new object();

    // OLED care: the lock screen is a still image, so it turns off a minute after you lock (never while you're using it)
    public static bool ScreenOffAfterLock
    {
        get { if (lockOff >= 0) return lockOff == 1; int s = LockScreenSeconds(); return s > 0 && s <= 60; } // (On writes exactly 60; Off copies the screen timeout, which can be 1-2 min)
        set
        {
            lockOff = value ? 1 : 0;
            Bg.Run(() =>
            {
                lock (powerGate)
                {
                    int want = lockOff;
                    if (want < 0) return; // (an earlier run already wrote the latest)
                    try
                    {
                        // Off = the lock screen stays on as long as the normal screen timeout (plugged in / battery)
                        string ac = "60", dc = "60";
                        if (want == 0)
                        {
                            string q = Powercfg("/q SCHEME_CURRENT SUB_VIDEO VIDEOIDLE");
                            Match a = Regex.Match(q, "AC Power Setting Index:\\s*0x([0-9a-fA-F]+)"), d = Regex.Match(q, "DC Power Setting Index:\\s*0x([0-9a-fA-F]+)");
                            ac = a.Success ? Convert.ToInt64(a.Groups[1].Value, 16).ToString() : "600";
                            dc = d.Success ? Convert.ToInt64(d.Groups[1].Value, 16).ToString() : "300";
                        }
                        Powercfg("/setacvalueindex SCHEME_CURRENT SUB_VIDEO VIDEOCONLOCK " + ac);
                        Powercfg("/setdcvalueindex SCHEME_CURRENT SUB_VIDEO VIDEOCONLOCK " + dc);
                        Powercfg("/setactive SCHEME_CURRENT");
                    }
                    finally { Interlocked.CompareExchange(ref lockOff, -1, want); } // (clicked again meanwhile: that run writes it)
                }
            });
        }
    }

    // Dark Windows and apps (dark pixels wear an OLED less)
    public static bool DarkMode
    {
        get { return Dword(Personalize, "AppsUseLightTheme", 1) == 0 && Dword(Personalize, "SystemUsesLightTheme", 1) == 0; }
        set
        {
            Registry.SetValue(Personalize, "AppsUseLightTheme", value ? 0 : 1, RegistryValueKind.DWord);
            Registry.SetValue(Personalize, "SystemUsesLightTheme", value ? 0 : 1, RegistryValueKind.DWord);
            IntPtr r;
            Native.SendMessageTimeout((IntPtr)0xFFFF, 0x1A, IntPtr.Zero, "ImmersiveColorSet", 2, 1000, out r);
        }
    }

    // On battery, sleep turns into hibernate after 3 hours (stops slow drain, e.g. in a bag)
    // (powercfg takes a moment: the answer is kept 5 minutes and read once in the background at start, so the System
    // tab and the "Optimized" popup don't wait for it on the UI thread)
    static int hibernate = -1;
    static DateTime hibernateAt;
    static bool hibernateReading;
    static int hibernateWant = -1; // switched, not yet written

    static void ReadHibernate()
    {
        lock (powerGate)
        {
            Match m = Regex.Match(Powercfg("/q SCHEME_CURRENT SUB_SLEEP HIBERNATEIDLE"), "DC Power Setting Index:\\s*0x([0-9a-fA-F]+)");
            long v = m.Success ? Convert.ToInt64(m.Groups[1].Value, 16) : 0;
            if (hibernateWant >= 0) return; // (a newer switch is about to be written: keep showing it)
            hibernate = v > 0 && v < 0x7FFFFFFF ? 1 : 0;
            hibernateAt = DateTime.UtcNow;
        }
    }

    public static bool HibernateAfterSleep
    {
        get
        {
            if (hibernate < 0) ReadHibernate(); // only if asked before Warm's read finished
            else if (DateTime.UtcNow - hibernateAt >= TimeSpan.FromMinutes(5) && !hibernateReading)
            {
                // Stale: answer with the kept value now, fresh one next time
                hibernateReading = true;
                Bg.Run(() => { try { ReadHibernate(); } finally { hibernateReading = false; } });
            }
            return hibernate == 1;
        }
        set
        {
            hibernate = hibernateWant = value ? 1 : 0;
            hibernateAt = DateTime.UtcNow;
            Bg.Run(() =>
            {
                lock (powerGate)
                {
                    int want = Interlocked.Exchange(ref hibernateWant, -1);
                    if (want < 0) return; // (an earlier run already wrote the latest)
                    Powercfg("/setdcvalueindex SCHEME_CURRENT SUB_SLEEP HIBERNATEIDLE " + (want == 1 ? 10800 : 0));
                    Powercfg("/setactive SCHEME_CURRENT");
                }
            });
        }
    }

    public static void Warm() { Bg.Run(ReadHibernate); }
}

// Windows' own accent colour follows the mode (Start, switches, highlights); window title bars stay plain.
// The accent you had is saved the first time and put back if this is turned off in Settings > System.
static class WindowsAccent
{

    const string AccentKey = @"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
    const string DwmKey = @"HKEY_CURRENT_USER\Software\Microsoft\Windows\DWM";
    public static bool Enabled; // only in the real app, never in --render/--preview
    static int applied;

    static int Abgr(Color c) { return unchecked((int)(0xFF000000u | ((uint)c.B << 16) | ((uint)c.G << 8) | c.R)); }

    // f > 0 lighter, f < 0 darker
    static Color Shade(Color c, float f) { return f >= 0 ? Ui.Mix(Color.White, c, f) : Ui.Mix(Color.Black, c, -f); }

    static void Broadcast()
    {
        IntPtr r;
        Native.SendMessageTimeout((IntPtr)0xFFFF, 0x1A, IntPtr.Zero, "ImmersiveColorSet", 2, 3000, out r); // WM_SETTINGCHANGE
    }

    static void SaveOriginal()
    {
        if (State.Get("orig_accent_palette") != null) return;
        var palette = Registry.GetValue(AccentKey, "AccentPalette", null) as byte[];
        if (palette == null) return;
        State.Set("orig_accent_palette", Convert.ToBase64String(palette));
        foreach (string name in new[] { "AccentColorMenu", "StartColorMenu" })
            State.Set("orig_accent_" + name, Registry.GetValue(AccentKey, name, 0));
        foreach (string name in new[] { "AccentColor", "ColorizationColor", "ColorPrevalence" })
            State.Set("orig_dwm_" + name, Registry.GetValue(DwmKey, name, 0));
    }

    // Called whenever the mode colour may have changed; does nothing if it's already applied
    public static void Follow(Color c)
    {
        if (!Enabled || !Feature.On("winaccent") || c.ToArgb() == applied) return;
        if (Native.FullscreenApp()) return; // (not mid-game: the change is broadcast to every window; the next pulse after it applies)
        applied = c.ToArgb();
        Bg.Run(() =>
        {
            SaveOriginal();
            // Same layout Windows uses: three lighter shades, the accent, three darker shades, one spare
            var shades = new[] { Shade(c, .55f), Shade(c, .35f), Shade(c, .15f), c, Shade(c, -.25f), Shade(c, -.45f), Shade(c, -.65f), Shade(c, -.8f) };
            var palette = new byte[32];
            for (int i = 0; i < 8; i++) { palette[i * 4] = shades[i].R; palette[i * 4 + 1] = shades[i].G; palette[i * 4 + 2] = shades[i].B; }
            Registry.SetValue(AccentKey, "AccentPalette", palette, RegistryValueKind.Binary);
            Registry.SetValue(AccentKey, "AccentColorMenu", Abgr(c), RegistryValueKind.DWord);
            Registry.SetValue(AccentKey, "StartColorMenu", Abgr(shades[4]), RegistryValueKind.DWord);
            Registry.SetValue(DwmKey, "AccentColor", Abgr(c), RegistryValueKind.DWord);
            Registry.SetValue(DwmKey, "ColorizationColor", unchecked((int)(0xC4000000u | ((uint)c.R << 16) | ((uint)c.G << 8) | c.B)), RegistryValueKind.DWord);
            Registry.SetValue(DwmKey, "ColorPrevalence", 0, RegistryValueKind.DWord); // plain title bars
            Broadcast();
        });
    }

    // Puts back the accent you had before
    public static void Restore()
    {
        applied = 0;
        string saved = State.Get("orig_accent_palette");
        if (saved == null) return;
        Bg.Run(() =>
        {
            Registry.SetValue(AccentKey, "AccentPalette", Convert.FromBase64String(saved), RegistryValueKind.Binary);
            foreach (string name in new[] { "AccentColorMenu", "StartColorMenu" })
                Registry.SetValue(AccentKey, name, (int)State.Long("orig_accent_" + name), RegistryValueKind.DWord);
            foreach (string name in new[] { "AccentColor", "ColorizationColor", "ColorPrevalence" })
                Registry.SetValue(DwmKey, name, (int)State.Long("orig_dwm_" + name), RegistryValueKind.DWord);
            Broadcast();
            // put back: the next switch-on saves whatever you have then (unless it was switched back on meanwhile: that
            // switch-on kept this saved copy and already applied the mode's colour, so clearing it would lose your accent)
            if (!Feature.On("winaccent")) State.Set("orig_accent_palette", null);
        });
    }
}

// "Optimize": old temp files and the DNS cache. NVIDIA game clips (Temp\Highlights) skip the 3-day temp rule;
// they have their own: deleted once older than ClipDays (checked daily, never mid-game). Clips you save from
// NVIDIA's gallery go to Videos and are never touched.
static class Optimizer
{
    [DllImport("dnsapi.dll")] static extern bool DnsFlushResolverCache();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr sec, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern uint GetFinalPathNameByHandle(SafeFileHandle h, StringBuilder path, uint size, uint flags);

    static readonly string[] Keep = { "Highlights", "claude" };

    public const int ClipDays = 5;

    public static string ClipsFolder() { return Path.Combine(Path.GetTempPath(), "Highlights"); }

    // Deletes clip files created and last changed more than ClipDays ago; folders stay (NVIDIA writes into them).
    // Skips files in use, and never follows folder shortcuts out of Highlights.
    public static double CleanClips() { return CleanTree(ClipsFolder(), DateTime.UtcNow.AddDays(-ClipDays)); }

    // Deletes files under root older than cutoff (both created and changed before it; MaxValue = all), skipping files
    // in use; folders stay, and folder links (junctions) are never followed, at the root or below
    // (also not through a link in a folder above root: this runs as admin on folders the user can change)
    public static double CleanTree(string rootPath, DateTime cutoff)
    {
        double freed = 0;
        var pending = new Stack<DirectoryInfo>();
        string under;
        try
        {
            var root = new DirectoryInfo(rootPath);
            if (!root.Exists || (root.Attributes & FileAttributes.ReparsePoint) != 0) return 0;
            string real = FinalPath(rootPath);
            if (real == null || !string.Equals(real, Path.GetFullPath(rootPath).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
            {
                Log.Write("Cleanup skipped " + rootPath + ": it leads to " + real);
                return 0;
            }
            under = real + "\\";
            pending.Push(root);
        }
        catch { return 0; }
        while (pending.Count > 0)
        {
            DirectoryInfo folder = pending.Pop();
            try
            {
                foreach (FileInfo f in folder.EnumerateFiles())
                {
                    try
                    {
                        if (f.LastWriteTimeUtc > cutoff || f.CreationTimeUtc > cutoff) continue;
                        long len = f.Length;
                        f.Delete();
                        freed += len;
                    }
                    catch { }
                }
                foreach (DirectoryInfo d in folder.EnumerateDirectories())
                {
                    if ((d.Attributes & FileAttributes.ReparsePoint) != 0) continue;
                    string real = FinalPath(d.FullName);
                    if (real != null && real.StartsWith(under, StringComparison.OrdinalIgnoreCase)) pending.Push(d);
                }
            }
            catch { }
        }
        return freed;
    }

    // Where a folder really is once every link on the way is followed; null if it can't be opened
    static string FinalPath(string dir)
    {
        // 0x80 read attributes; share read/write/delete; open existing; backup semantics (needed to open a folder)
        using (SafeFileHandle h = CreateFile(dir, 0x80, 7, IntPtr.Zero, 3, 0x02000000, IntPtr.Zero))
        {
            if (h.IsInvalid) return null;
            var sb = new StringBuilder(1024);
            uint n = GetFinalPathNameByHandle(h, sb, (uint)sb.Capacity, 0);
            if (n == 0 || n >= sb.Capacity) return null;
            string p = sb.ToString();
            if (p.StartsWith(@"\\?\UNC\")) p = @"\\" + p.Substring(8);
            else if (p.StartsWith(@"\\?\")) p = p.Substring(4);
            return p.TrimEnd('\\');
        }
    }

    // Self-check: CleanTree empties a plain folder but deletes nothing reached through a folder link
    public static string CleanTreeCheck()
    {
        string dir = Path.Combine(Path.GetTempPath(), "cleantree-check-" + Guid.NewGuid().ToString("N"));
        string plain = Path.Combine(dir, "plain"), target = Path.Combine(dir, "target"), link = Path.Combine(dir, "link");
        try
        {
            Directory.CreateDirectory(plain);
            Directory.CreateDirectory(Path.Combine(target, "sub"));
            File.WriteAllText(Path.Combine(plain, "a.txt"), "x");
            File.WriteAllText(Path.Combine(target, @"sub\b.txt"), "x");
            var psi = new ProcessStartInfo("cmd.exe", "/c mklink /J \"" + link + "\" \"" + target + "\"") { CreateNoWindow = true, UseShellExecute = false };
            using (Process p = Process.Start(psi)) p.WaitForExit();
            if (!Directory.Exists(Path.Combine(link, "sub"))) return "FAIL could not make the junction";
            CleanTree(plain, DateTime.MaxValue);
            if (File.Exists(Path.Combine(plain, "a.txt"))) return "FAIL plain file was not deleted";
            CleanTree(Path.Combine(link, "sub"), DateTime.MaxValue); // sub is a normal folder; its parent is the link
            if (!File.Exists(Path.Combine(target, @"sub\b.txt"))) return "FAIL deleted a file through the junction";
            return "PASS plain folder cleaned, nothing deleted through the junction";
        }
        catch (Exception e) { return "FAIL " + e.Message; }
        finally
        {
            try { if (Directory.Exists(link)) Directory.Delete(link); } catch { } // removes the link only
            try { Directory.Delete(dir, true); } catch { }
        }
    }

    // Sizes come with the directory listing, so this doesn't open every file
    public static double FolderBytes(string folder)
    {
        double sum = 0;
        try { foreach (FileInfo f in new DirectoryInfo(folder).EnumerateFiles("*", SearchOption.AllDirectories)) sum += f.Length; }
        catch { }
        return sum;
    }

    // Deletes files created and last changed more than 3 days ago; skips anything in use or locked.
    // Never follows folder shortcuts (junctions/symlinks), which could point outside Temp.
    static double Clean(DirectoryInfo folder, bool top, DateTime cutoff)
    {
        double freed = 0;
        try
        {
            foreach (FileInfo f in folder.EnumerateFiles())
            {
                try
                {
                    // Unpacked files keep their old "modified" date, so the "created" date has to be old too
                    if (f.LastWriteTimeUtc > cutoff || f.CreationTimeUtc > cutoff) continue;
                    long len = f.Length;
                    f.Delete();
                    freed += len;
                }
                catch { }
            }
            foreach (DirectoryInfo d in folder.EnumerateDirectories())
            {
                if ((d.Attributes & FileAttributes.ReparsePoint) != 0) continue;
                if (top && Array.IndexOf(Keep, d.Name) >= 0) continue;
                freed += Clean(d, false, cutoff);
                try
                {
                    if (d.CreationTimeUtc < cutoff)
                        using (IEnumerator<FileSystemInfo> entries = d.EnumerateFileSystemInfos().GetEnumerator())
                            if (!entries.MoveNext()) d.Delete(); // empty and old
                }
                catch { }
            }
        }
        catch { }
        return freed;
    }

    // Runs on a background thread; the caller records when it ran
    public static double Run()
    {
        DateTime cutoff = DateTime.UtcNow.AddDays(-3);
        double freed = Clean(new DirectoryInfo(Path.GetTempPath()), true, cutoff);
        freed += Clean(new DirectoryInfo(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "Temp")), true, cutoff);
        freed += CleanClips();
        try { DnsFlushResolverCache(); } catch { }
        return freed;
    }
}

// The Slash light strip on the lid, driven with the same HID commands G-Helper uses. Plays a short
// animation for an event, then puts back the lighting you chose in G-Helper. Does nothing when G-Helper
// has the lighting off, or "off on battery" while you're unplugged.
static class Slash
{
    [DllImport("hid.dll")] static extern void HidD_GetHidGuid(out Guid guid);
    [DllImport("hid.dll", SetLastError = true)] static extern bool HidD_SetFeature(SafeFileHandle h, byte[] buffer, int length);
    [DllImport("hid.dll", SetLastError = true)] static extern bool HidD_GetFeature(SafeFileHandle h, byte[] buffer, int length);
    [DllImport("hid.dll")] static extern bool HidD_GetPreparsedData(SafeFileHandle h, out IntPtr data);
    [DllImport("hid.dll")] static extern bool HidD_FreePreparsedData(IntPtr data);
    [DllImport("hid.dll")] static extern int HidP_GetCaps(IntPtr data, out HidCaps caps);
    [DllImport("hid.dll")] static extern int HidP_GetValueCaps(int reportType, IntPtr caps, ref ushort length, IntPtr data);
    [DllImport("hid.dll")] static extern int HidP_GetButtonCaps(int reportType, IntPtr caps, ref ushort length, IntPtr data);
    [DllImport("setupapi.dll")] static extern IntPtr SetupDiGetClassDevs(ref Guid cls, IntPtr enumerator, IntPtr hwnd, uint flags);
    [DllImport("setupapi.dll")] static extern bool SetupDiEnumDeviceInterfaces(IntPtr set, IntPtr info, ref Guid cls, uint index, ref InterfaceData data);
    [DllImport("setupapi.dll", CharSet = CharSet.Unicode)]
    static extern bool SetupDiGetDeviceInterfaceDetail(IntPtr set, ref InterfaceData data, IntPtr detail, int size, out int required, IntPtr info);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr sec, uint disposition, uint flags, IntPtr template);

    [StructLayout(LayoutKind.Sequential)]
    struct InterfaceData { public int Size; public Guid ClassGuid; public int Flags; public IntPtr Reserved; }

    [StructLayout(LayoutKind.Sequential)]
    struct HidCaps
    {
        public ushort Usage, UsagePage, InputReportByteLength, OutputReportByteLength, FeatureReportByteLength;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 17)] public ushort[] Reserved;
        public ushort NumberLinkCollectionNodes, NumberInputButtonCaps, NumberInputValueCaps, NumberInputDataIndices,
            NumberOutputButtonCaps, NumberOutputValueCaps, NumberOutputDataIndices,
            NumberFeatureButtonCaps, NumberFeatureValueCaps, NumberFeatureDataIndices;
    }

    // Animation codes, in G-Helper's order (its "matrix_running" setting is an index into this)
    static readonly byte[] Modes = { 0x10, 0x12, 0x13, 0x1D, 0x1A, 0x19, 0x25, 0x24, 0x26, 0x32, 0x33, 0x34, 0x42, 0x43, 0x44, 0x06, 0x60, 0x61, 0x62 };
    public const byte Loading = 0x13, BitStream = 0x1D, Flux = 0x25, Hazard = 0x32;

    static string path;
    static byte reportId;
    static int length;
    static bool searched, playing;

    static List<string> HidPaths()
    {
        var paths = new List<string>();
        Guid hid;
        HidD_GetHidGuid(out hid);
        IntPtr set = SetupDiGetClassDevs(ref hid, IntPtr.Zero, IntPtr.Zero, 0x12); // present, interfaces
        if (set == new IntPtr(-1)) return paths;
        try
        {
            var data = new InterfaceData { Size = Marshal.SizeOf(typeof(InterfaceData)) };
            for (uint i = 0; SetupDiEnumDeviceInterfaces(set, IntPtr.Zero, ref hid, i, ref data); i++)
            {
                int size;
                SetupDiGetDeviceInterfaceDetail(set, ref data, IntPtr.Zero, 0, out size, IntPtr.Zero);
                if (size <= 0) continue;
                IntPtr detail = Marshal.AllocHGlobal(size);
                try
                {
                    Marshal.WriteInt32(detail, IntPtr.Size == 8 ? 8 : 6); // cbSize of SP_DEVICE_INTERFACE_DETAIL_DATA_W
                    if (SetupDiGetDeviceInterfaceDetail(set, ref data, detail, size, out size, IntPtr.Zero))
                        paths.Add(Marshal.PtrToStringUni(new IntPtr(detail.ToInt64() + 4)));
                }
                finally { Marshal.FreeHGlobal(detail); }
            }
        }
        finally { Native.SetupDiDestroyDeviceInfoList(set); }
        return paths;
    }

    static SafeFileHandle Open(string p)
    {
        return CreateFile(p, 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
    }

    // Does this HID collection have a feature report with this id? (both caps structs are 72 bytes, ReportID at +2)
    static bool HasFeatureReport(IntPtr data, HidCaps caps, byte id)
    {
        foreach (int buttons in new[] { 0, 1 })
        {
            ushort count = buttons == 1 ? caps.NumberFeatureButtonCaps : caps.NumberFeatureValueCaps;
            if (count == 0) continue;
            IntPtr buf = Marshal.AllocHGlobal(count * 72);
            try
            {
                int status = buttons == 1 ? HidP_GetButtonCaps(2, buf, ref count, data) : HidP_GetValueCaps(2, buf, ref count, data);
                if (status != 0x00110000) continue; // HIDP_STATUS_SUCCESS
                for (int i = 0; i < count; i++) if (Marshal.ReadByte(buf, i * 72 + 2) == id) return true;
            }
            finally { Marshal.FreeHGlobal(buf); }
        }
        return false;
    }

    // Same order as G-Helper: the Aura interface (0x19B6, report 0x5D) first, then 0x193B with report 0x5E
    static bool Find()
    {
        if (searched) return path != null;
        searched = true;
        List<string> paths = HidPaths();
        foreach (var candidate in new[] { new { Pid = "pid_19b6", Id = (byte)0x5D }, new { Pid = "pid_193b", Id = (byte)0x5E } })
            foreach (string p in paths)
            {
                if (p.IndexOf("vid_0b05&" + candidate.Pid, StringComparison.OrdinalIgnoreCase) < 0) continue;
                using (SafeFileHandle h = Open(p))
                {
                    IntPtr data;
                    if (h.IsInvalid || !HidD_GetPreparsedData(h, out data)) continue;
                    try
                    {
                        HidCaps caps;
                        if (HidP_GetCaps(data, out caps) != 0x00110000 || caps.FeatureReportByteLength < 128 || !HasFeatureReport(data, caps, candidate.Id)) continue;
                        path = p;
                        reportId = candidate.Id;
                        length = caps.FeatureReportByteLength;
                        return true;
                    }
                    finally { HidD_FreePreparsedData(data); }
                }
            }
        return false;
    }

    static void Send(SafeFileHandle h, params byte[] command)
    {
        var buf = new byte[length];
        buf[0] = reportId;
        Array.Copy(command, 0, buf, 1, Math.Min(command.Length, length - 1));
        HidD_SetFeature(h, buf, length);
    }

    static void Init(SafeFileHandle h)
    {
        Send(h, 0xD7, 0x00, 0x00, 0x01, 0xAC);
        Send(h, 0xD2, 0x02, 0x01, 0x08, 0xAB);
    }

    static void SetMode(SafeFileHandle h, byte mode)
    {
        Send(h, 0xD2, 0x03, 0x00, 0x0C);
        var reply = new byte[length];
        reply[0] = reportId;
        if (HidD_GetFeature(h, reply, length) && reply[5] == 0x01)
        {
            reply[1] = 0xD3;
            reply[2] = 0x04;
            reply[6] = mode;
            HidD_SetFeature(h, reply, length);
        }
        else Send(h, 0xD3, 0x04, 0x00, 0x0C, 0x01, mode, 0x02, 0x42, 0x03, 0x13, 0x04, 0x11, 0x05, 0x12, 0x06, 0x13);
    }

    static void SetOptions(SafeFileHandle h, int brightness, int interval)
    {
        Send(h, 0xD3, 0x03, 0x01, 0x08, 0xAB, 0xFF, 0x01, 0x01, 0x06, (byte)Math.Min(255, brightness * 85.333), 0xFF, (byte)interval);
    }

    // Plays an animation for 6 seconds, then restores G-Helper's lighting
    public static void Play(byte mode)
    {
        if (playing || !Feature.On("slash")) return;
        int brightness = GHelper.ConfigInt("matrix_brightness", 0), running = GHelper.ConfigInt("matrix_running", 0);
        int interval = GHelper.ConfigInt("matrix_interval", 0);
        if (brightness == 0 || (GHelper.ConfigInt("matrix_auto", 0) == 1 && !Native.OnAc())) return; // lighting off (or off on battery)
        if (running < 0 || running >= Modes.Length) return;                        // battery / audio / dark modes: can't be put back
        if (running == 15 && GHelper.Has("slash_custom")) return;                  // a custom static pattern: same
        playing = true;
        Bg.Run(() =>
        {
            try
            {
                if (!Find()) return;
                using (SafeFileHandle h = Open(path))
                {
                    if (h.IsInvalid) return;
                    Send(h, 0xD8, 0x02, 0x00, 0x01, 0x00); // enabled
                    Init(h);
                    SetMode(h, mode);
                    SetOptions(h, 3, 0);                    // full brightness for the alert
                }
                Thread.Sleep(6000);
                using (SafeFileHandle h = Open(path))
                {
                    if (h.IsInvalid) return;
                    Init(h);
                    SetMode(h, Modes[running]);
                    SetOptions(h, brightness, interval);
                    Send(h, 0xD4, 0x00, 0x00, 0x01, 0xAB); // save, as G-Helper does
                }
            }
            finally { Bg.Post(() => playing = false); }
        });
    }

    public static bool Present() { return Find(); }
}

// A small ROG-style box for a quick note (Ctrl+Alt+N). Enter saves it with the time to
// Documents\Quick Notes.txt; Shift+Enter starts a new line; Esc or X closes without saving.
class NoteForm : RogForm
{
    public static readonly string FilePath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "Quick Notes.txt");
    readonly TextBox box;

    public NoteForm() : base(true)
    {
        int w = Ui.S(420), h = Ui.S(170), pad = Ui.S(16);
        SetShape(new Size(w, h));
        Rectangle wa = Screen.PrimaryScreen.WorkingArea;
        Location = new Point(wa.Right - w - pad, wa.Bottom - h - pad);
        CaptureGlass(Bounds);
        box = new TextBox
        {
            Multiline = true, AcceptsReturn = false, BorderStyle = BorderStyle.None, BackColor = Ui.Row, ForeColor = Ui.Text,
            Font = Ui.Menu, Bounds = new Rectangle(pad + Ui.S(10), Ui.S(52), w - 2 * pad - Ui.S(20), Ui.S(70))
        };
        Controls.Add(box);
        AddCloseButton();
        Shown += (s, e) => box.Focus();
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        if (e.KeyCode == Keys.Escape) { CloseAnimated(); e.Handled = e.SuppressKeyPress = true; }
        else if (e.KeyCode == Keys.Enter && e.Shift) { box.SelectedText = Environment.NewLine; e.Handled = e.SuppressKeyPress = true; }
        else if (e.KeyCode == Keys.Enter) { if (SaveNote()) CloseAnimated(); else System.Media.SystemSounds.Beep.Play(); e.Handled = e.SuppressKeyPress = true; } // couldn't save: stays open, Enter tries again
        base.OnKeyDown(e);
    }

    // False when the file couldn't be written (OneDrive or antivirus holding it): the box then stays open with the text
    bool SaveNote()
    {
        string text = box.Text.Trim();
        if (text.Length == 0) return true;
        try
        {
            File.AppendAllText(FilePath, DateTime.Now.ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture) + "  " +
                text.Replace(Environment.NewLine, Environment.NewLine + "                  ") + Environment.NewLine);
            return true;
        }
        catch (Exception e) { Log.Write(e); return false; }
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        int w = ClientSize.Width, h = ClientSize.Height, pad = Ui.S(16);
        PaintFrame(g);
        Ui.DrawText(g, "QUICK NOTE", Ui.Overline, Ui.Muted, new Rectangle(pad, Ui.S(18), w - 2 * pad - Ui.S(100), Ui.S(16)), TextFormatFlags.Top);
        var field = new Rectangle(pad, Ui.S(44), w - 2 * pad, Ui.S(86));
        Ui.FillRound(g, field, Ui.S(12), Ui.Row, true); // solid, so it matches the text box inside it
        Ui.DrawText(g, "Enter to save · Shift+Enter new line · Esc to close", Ui.Footer, Ui.Muted,
            new Rectangle(pad, h - Ui.S(34), w - 2 * pad, Ui.S(22)), TextFormatFlags.VerticalCenter);
    }
}

// Darkens the screen by half over a paused fullscreen game or video (OLED care). Click-through, never
// takes focus; disappears as soon as you touch the mouse/keyboard, sound plays, or you leave fullscreen.
class Dimmer : Form
{
    public Dimmer(Rectangle screen)
    {
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        StartPosition = FormStartPosition.Manual;
        BackColor = Color.Black;
        Opacity = 0.5;
        Bounds = screen;
    }

    protected override bool ShowWithoutActivation { get { return true; } }

    protected override CreateParams CreateParams
    {
        get
        {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= 0x80 | 0x8 | 0x20 | 0x80000 | 0x08000000; // toolwindow, topmost, click-through, layered, no-activate
            return cp;
        }
    }
}

// Pinning windows on top, spotting frozen apps, and checking the hotkey's keys are released
static class WindowTools
{
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] static extern bool IsHungAppWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int index);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attribute, out Native.RECT rect, int size);

    static readonly int OwnPid = Process.GetCurrentProcess().Id;

    // An ordinary app window (not the desktop, the taskbar, or this app)
    public static bool AppWindow(IntPtr h)
    {
        if (h == IntPtr.Zero) return false;
        var cls = new StringBuilder(64);
        Native.GetClassName(h, cls, cls.Capacity);
        string c = cls.ToString();
        if (c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd") return false;
        int pid;
        Native.GetWindowThreadProcessId(h, out pid);
        return pid != OwnPid;
    }

    // The visible frame (GetWindowRect also counts Windows 11's invisible resize border)
    public static Rectangle Frame(IntPtr h)
    {
        Native.RECT r;
        if (DwmGetWindowAttribute(h, 9, out r, Marshal.SizeOf(typeof(Native.RECT))) != 0) Native.GetWindowRect(h, out r); // DWMWA_EXTENDED_FRAME_BOUNDS
        return Rectangle.FromLTRB(r.Left, r.Top, r.Right, r.Bottom);
    }

    public static void SetOnTop(IntPtr h, bool on)
    {
        SetWindowPos(h, new IntPtr(on ? -1 : -2), 0, 0, 0, 0, 0x1 | 0x2 | 0x10); // HWND_TOPMOST / NOTOPMOST; no size, move or focus change
    }

    public static bool Frozen(IntPtr h) { return IsHungAppWindow(h); }

    // Ctrl, Alt, Shift and Windows keys all released
    public static bool ModifiersUp()
    {
        foreach (int vk in new[] { 0x11, 0x12, 0x10, 0x5B, 0x5C }) if ((Native.GetAsyncKeyState(vk) & 0x8000) != 0) return false;
        return true;
    }
}

// Thin red frame around a window pinned on top. Click-through, never takes focus.
class PinBorder : Form
{
    public PinBorder()
    {
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        StartPosition = FormStartPosition.Manual;
        BackColor = Color.Magenta;
        TransparencyKey = Color.Magenta; // only the frame is drawn
    }

    protected override bool ShowWithoutActivation { get { return true; } }

    protected override CreateParams CreateParams
    {
        get
        {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= 0x80 | 0x8 | 0x20 | 0x80000 | 0x08000000; // toolwindow, topmost, click-through, layered, no-activate
            return cp;
        }
    }

    // Sits 2 px outside the window, so the window itself is never covered
    public void Follow(IntPtr window)
    {
        if (WindowTools.IsIconic(window)) { if (Visible) Hide(); return; }
        Rectangle r = WindowTools.Frame(window);
        r.Inflate(Ui.S(2), Ui.S(2));
        if (Bounds != r) Bounds = r;
        if (!Visible) Show();
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        e.Graphics.Clear(Color.Magenta);
        int t = Ui.S(2);
        using (var b = new SolidBrush(Ui.Accent))
        {
            e.Graphics.FillRectangle(b, 0, 0, Width, t);
            e.Graphics.FillRectangle(b, 0, Height - t, Width, t);
            e.Graphics.FillRectangle(b, 0, 0, t, Height);
            e.Graphics.FillRectangle(b, Width - t, 0, t, Height);
        }
    }
}

// Text snippets: type a code like ;email followed by Space, Enter or Tab, and it's replaced with your text.
// Codes live in Documents\Text Snippets.txt as ";code = text" lines ("\n" = new line).
// The keyboard hook runs on its own thread with its own message loop, so nothing else in this app can ever
// delay your typing, and it's only installed while the file has at least one snippet.
static class Snippets
{
    public static readonly string FilePath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "Text Snippets.txt");

    delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern IntPtr SetWindowsHookEx(int id, HookProc proc, IntPtr module, uint thread);
    [DllImport("user32.dll")] static extern bool UnhookWindowsHookEx(IntPtr hook);
    [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern int GetMessage(out Msg msg, IntPtr hwnd, uint min, uint max);
    [DllImport("user32.dll")] static extern bool PostThreadMessage(uint thread, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern uint SendInput(uint count, Input[] inputs, int size);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandle(string name);

    [StructLayout(LayoutKind.Sequential)] struct Msg { public IntPtr Hwnd; public uint Message; public IntPtr WParam, LParam; public uint Time; public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct KeyInfo { public uint Vk, Scan, Flags, Time; public IntPtr Extra; }
    [StructLayout(LayoutKind.Sequential)] struct MouseInput { public int Dx, Dy; public uint Data, Flags, Time; public IntPtr Extra; }
    [StructLayout(LayoutKind.Sequential)] struct KeybdInput { public ushort Vk, Scan; public uint Flags, Time; public IntPtr Extra; }
    [StructLayout(LayoutKind.Explicit)] struct InputUnion { [FieldOffset(0)] public MouseInput Mi; [FieldOffset(0)] public KeybdInput Ki; }
    [StructLayout(LayoutKind.Sequential)] struct Input { public uint Type; public InputUnion U; } // INPUT: 40 bytes on 64-bit

    static volatile Dictionary<string, string> codes; // replaced as a whole, so the hook thread always sees a complete set
    static DateTime fileTime = DateTime.MaxValue;
    static Thread thread;
    static uint threadId;
    static IntPtr hook;
    static HookProc proc; // kept referenced so the garbage collector can't free it while Windows calls it
    static readonly StringBuilder typed = new StringBuilder(); // hook thread only

    public static int Count { get { var c = codes; return c == null ? 0 : c.Count; } }

    // Reloads the file when it changes (checked every 30 s and when the panel opens)
    public static void Refresh()
    {
        DateTime t;
        try { t = File.Exists(FilePath) ? File.GetLastWriteTimeUtc(FilePath) : DateTime.MinValue; } catch { return; }
        if (t == fileTime) return;
        fileTime = t;
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            if (t != DateTime.MinValue)
                foreach (string raw in File.ReadAllLines(FilePath))
                {
                    string line = raw.Trim();
                    int eq = line.IndexOf('=');
                    if (line.Length == 0 || line[0] != ';' || eq < 2) continue;
                    string key = line.Substring(0, eq).Trim();
                    bool valid = key.Length > 1;
                    for (int i = 1; i < key.Length; i++) if (!char.IsLetterOrDigit(key[i])) valid = false;
                    if (valid) map[key] = line.Substring(eq + 1).Trim().Replace("\\n", "\n");
                }
        }
        catch (Exception e) { Log.Write(e); fileTime = DateTime.MinValue.AddTicks(1); return; } // locked for a moment: keep the codes we had, read again next time
        codes = map;
        if (map.Count > 0) Start(); else Stop();
    }

    public static void CreateFileIfMissing()
    {
        if (File.Exists(FilePath)) return;
        File.WriteAllLines(FilePath, new[] {
            "# Text snippets: type the code, then Space (or Enter / Tab), and it's replaced with the text.",
            "# One per line:   ;code = text      Codes start with ; and use letters/numbers. \\n = new line.",
            "# Save this file; changes are picked up within 30 seconds. Examples (remove the # to use them):",
            "# ;addr = 12 Example Street, Your City",
            "# ;sig = Thanks,\\nYour name" });
    }

    static void Start()
    {
        if (thread != null) return;
        thread = new Thread(() =>
        {
            threadId = GetCurrentThreadId();
            proc = OnKey;
            hook = SetWindowsHookEx(13, proc, GetModuleHandle(null), 0); // WH_KEYBOARD_LL
            if (hook == IntPtr.Zero) { Log.Write("Couldn't start text snippets (keyboard hook refused)"); return; }
            Msg msg;
            while (GetMessage(out msg, IntPtr.Zero, 0, 0) > 0) { }
            UnhookWindowsHookEx(hook);
        }) { IsBackground = true, Name = "Snippets", Priority = ThreadPriority.Highest }; // Windows drops a hook that answers too slowly when a game fills the CPU
        thread.Start();
    }

    public static void Stop()
    {
        if (thread == null) return;
        PostThreadMessage(threadId, 0x12, IntPtr.Zero, IntPtr.Zero); // WM_QUIT ends the loop and removes the hook
        thread = null;
    }

    static IntPtr OnKey(int code, IntPtr wParam, IntPtr lParam)
    {
        try
        {
            if (code >= 0 && ((int)wParam == 0x100 || (int)wParam == 0x104)) // key down
            {
                var k = (KeyInfo)Marshal.PtrToStructure(lParam, typeof(KeyInfo));
                if ((k.Flags & 0x10) == 0 && Track(k.Vk)) return (IntPtr)1; // not our own typing; swallow the key that completed a code
            }
        }
        catch { }
        return CallNextHookEx(hook, code, wParam, lParam);
    }

    static bool Down(int vk) { return (Native.GetAsyncKeyState(vk) & 0x8000) != 0; }

    // true = this key finished a snippet code: the code is erased and the text typed instead
    static bool Track(uint vk)
    {
        if (vk == 0x10 || vk == 0xA0 || vk == 0xA1) return false; // Shift on its own
        bool shift = Down(0x10);
        if (Down(0x11) || Down(0x12) || Down(0x5B)) { typed.Length = 0; return false; } // shortcuts reset it
        if (vk == 0xBA && !shift) { typed.Length = 0; typed.Append(';'); return false; } // ; (US layout)
        if (typed.Length > 0 && typed.Length < 32 && ((vk >= 0x41 && vk <= 0x5A) || (vk >= 0x30 && vk <= 0x39 && !shift)))
        {
            typed.Append(char.ToLowerInvariant((char)vk));
            return false;
        }
        if (vk == 0x08) { if (typed.Length > 0) typed.Length--; return false; } // Backspace
        string code = typed.ToString(), text = null;
        typed.Length = 0;
        var map = codes;
        bool trigger = vk == 0x20 || vk == 0x0D || vk == 0x09; // Space, Enter, Tab
        if (!trigger || code.Length < 2 || map == null || !map.TryGetValue(code, out text)) return false;
        ThreadPool.QueueUserWorkItem(_ => Type(code.Length, text, (ushort)vk));
        return true;
    }

    static void Type(int erase, string text, ushort trigger)
    {
        Thread.Sleep(15);
        var keys = new List<Input>();
        for (int i = 0; i < erase; i++) AddKey(keys, 0x08);
        foreach (char ch in text)
        {
            if (ch == '\n') AddKey(keys, 0x0D);
            else if (ch != '\r') { keys.Add(Unicode(ch, false)); keys.Add(Unicode(ch, true)); }
        }
        AddKey(keys, trigger); // the Space/Enter/Tab you pressed
        SendInput((uint)keys.Count, keys.ToArray(), Marshal.SizeOf(typeof(Input)));
    }

    static void AddKey(List<Input> keys, ushort vk)
    {
        foreach (uint flags in new uint[] { 0, 2 })
        {
            var i = new Input { Type = 1 };
            i.U.Ki = new KeybdInput { Vk = vk, Flags = flags };
            keys.Add(i);
        }
    }

    static Input Unicode(char c, bool up)
    {
        var i = new Input { Type = 1 };
        i.U.Ki = new KeybdInput { Scan = c, Flags = 4u | (up ? 2u : 0u) }; // KEYEVENTF_UNICODE
        return i;
    }
}

// Learns each mode's real battery drain (watts) from samples taken while on battery
static class BatteryStats
{
    static readonly string FilePath = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "battery-stats.txt");
    static Dictionary<int, double> watts;

    // false if the file exists but can't be read right now (as State.Load): a later Sample must not overwrite
    // what was learned with a single mode
    static bool Load()
    {
        if (watts != null) return true;
        var v = new Dictionary<int, double>();
        try
        {
            // A save that failed halfway can leave only the .tmp (Windows' replace step may have removed the original)
            string path = !File.Exists(FilePath) && File.Exists(FilePath + ".tmp") ? FilePath + ".tmp" : FilePath;
            foreach (string line in File.ReadAllLines(path))
            {
                string[] p = line.Split('=');
                int mode; double w;
                if (p.Length == 2 && int.TryParse(p[0], out mode) &&
                    double.TryParse(p[1], NumberStyles.Float, CultureInfo.InvariantCulture, out w)) v[mode] = w;
            }
        }
        catch (FileNotFoundException) { }
        catch (DirectoryNotFoundException) { }
        catch { return false; }
        watts = v;
        return true;
    }

    public static double Watts(int mode, double fallback)
    {
        double w;
        return Load() && watts.TryGetValue(mode, out w) ? w : fallback;
    }

    public static void Sample(int mode, double w)
    {
        if (mode < 0 || w < 1 || w > 200) return;
        if (!Load()) return;
        double old;
        watts[mode] = watts.TryGetValue(mode, out old) ? old * 0.8 + w * 0.2 : w;
        if (State.ReadOnly) return;
        try
        {
            var lines = new List<string>();
            foreach (var kv in watts) lines.Add(kv.Key + "=" + kv.Value.ToString("0.0", CultureInfo.InvariantCulture));
            State.WriteAtomic(FilePath, lines.ToArray());
        }
        catch (Exception e) { Log.Write(e); }
    }

    // "3h 05m" / "42m" for the given remaining energy (mWh) at this mode's drain
    public static string TimeLeft(double remainingMwh, int mode, double fallbackWatts)
    {
        double w = Watts(mode, fallbackWatts);
        if (remainingMwh <= 0 || w <= 0) return null;
        return Session.Duration(remainingMwh / 1000.0 / w * 60);
    }
}

static class Ui
{
    public static float K = 1f;
    public static int S(float v) { return (int)Math.Round(v * K); }

    public static readonly Color Bg = Color.FromArgb(13, 13, 17);
    public static readonly Color Border = Color.FromArgb(42, 42, 50);
    public static readonly Color Row = Color.FromArgb(23, 23, 29);
    public static readonly Color RowHover = Color.FromArgb(33, 33, 41);
    public static readonly Color Red = Color.FromArgb(255, 30, 58);
    public static readonly Color Amber = Color.FromArgb(255, 176, 32);
    public static readonly Color Text = Color.FromArgb(244, 244, 248);
    public static readonly Color Muted = Color.FromArgb(208, 208, 218); // (brighter than before: it sits on glass over any page)

    // Golden Gate glass: neutral white on frosted, rounded glass (same look as the Glass app)
    public static readonly Color Card = Color.FromArgb(22, 255, 255, 255);
    public static readonly Color CardHover = Color.FromArgb(38, 255, 255, 255);
    public static readonly Color CardOn = Color.FromArgb(58, 255, 255, 255);
    public static readonly Color Line = Color.FromArgb(30, 255, 255, 255);
    public static readonly Color On = Color.FromArgb(238, 238, 243);   // switched-on things
    public static readonly Color Ink = Color.FromArgb(26, 26, 32);     // glyphs on a white circle

    // The active mode's colour: only the small dot on the active mode (and the tray icon, Windows accent)
    public static Color Accent = Red;
    public static bool Glass = true; // frosted background behind the panel and popups

    public static Color ModeColor(string mode)
    {
        switch (mode)
        {
            case "Silent": return Color.FromArgb(0, 200, 255);
            case "Plugged In": return Color.FromArgb(139, 92, 246);
            case "Turbo": return Color.FromArgb(255, 106, 26);
            case "Max Battery": return Color.FromArgb(34, 212, 123);
            default: return Red; // Balanced, Battery Gaming and anything else
        }
    }

    // true if it changed
    public static bool SetAccent(Color c)
    {
        if (c.ToArgb() == Accent.ToArgb()) return false;
        Accent = c;
        return true;
    }

    public static Color Mix(Color a, Color b, float t)
    {
        return Color.FromArgb((int)(a.R * t + b.R * (1 - t)), (int)(a.G * t + b.G * (1 - t)), (int)(a.B * t + b.B * (1 - t)));
    }

    public static string IconFamily;
    public static Font Overline, Title, RowTitle, RowDesc, Tag, Footer, Icon, SmallIcon, Key, Menu, MenuBold, TileIcon, TileSub;

    public static void Init()
    {
        using (var f = new Font("Segoe Fluent Icons", 10)) IconFamily = f.Name == "Segoe Fluent Icons" ? f.Name : "Segoe MDL2 Assets";
        string display = Family("Segoe UI Variable Display Semib", "Segoe UI");
        string semibold = Family("Segoe UI Variable Text Semibold", "Segoe UI");
        string text = Family("Segoe UI Variable Text", "Segoe UI");
        Overline = new Font(semibold, 7.5f);
        Title = new Font(display, 14f);
        RowTitle = new Font(semibold, 10.5f);
        RowDesc = new Font(text, 8.5f);
        Tag = new Font(semibold, 7f);
        Footer = new Font(text, 8.5f);
        Key = new Font(semibold, 8f);
        Icon = new Font(IconFamily, 13f);
        SmallIcon = new Font(IconFamily, 10f);
        Menu = new Font(text, 9.5f);
        MenuBold = new Font(semibold, 9.5f);
        TileIcon = new Font(IconFamily, 11f);
        TileSub = new Font(text, 8f);
    }

    static string Family(string wanted, string fallback)
    {
        using (var f = new Font(wanted, 10)) return f.Name == wanted ? wanted : fallback;
    }

    public static GraphicsPath RoundPath(RectangleF r, float radius)
    {
        var p = new GraphicsPath();
        float d = Math.Max(1, Math.Min(2 * radius, Math.Min(r.Width, r.Height)));
        p.AddArc(r.Left, r.Top, d, d, 180, 90);
        p.AddArc(r.Right - d, r.Top, d, d, 270, 90);
        p.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90);
        p.AddArc(r.Left, r.Bottom - d, d, d, 90, 90);
        p.CloseFigure();
        return p;
    }

    // Rounded card: translucent white fill and a faint rim
    public static void FillRound(Graphics g, Rectangle r, int radius, Color fill, bool rim)
    {
        SmoothingMode old = g.SmoothingMode;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (GraphicsPath p = RoundPath(new RectangleF(r.X + 0.5f, r.Y + 0.5f, r.Width - 1, r.Height - 1), radius))
        {
            using (var b = new SolidBrush(fill)) g.FillPath(b, p);
            if (rim) using (var pen = new Pen(Line)) g.DrawPath(pen, p);
        }
        g.SmoothingMode = old;
    }

    // Round icon button face: white with a dark glyph when on, glass with a white glyph when off
    public static void Circle(Graphics g, Rectangle r, string glyph, Font font, bool on, bool hover)
    {
        SmoothingMode old = g.SmoothingMode;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (var b = new SolidBrush(on ? On : hover ? Color.FromArgb(76, 255, 255, 255) : CardOn)) g.FillEllipse(b, r);
        g.SmoothingMode = old;
        DrawText(g, glyph, font, on ? Ink : Text, r, TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
    }

    public static void Dot(Graphics g, int x, int y, int size, Color c)
    {
        SmoothingMode old = g.SmoothingMode;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (var b = new SolidBrush(c)) g.FillEllipse(b, x, y, size, size);
        g.SmoothingMode = old;
    }

    public static void DrawText(Graphics g, string text, Font font, Color color, Rectangle box, TextFormatFlags extra)
    {
        TextRenderer.DrawText(g, text, font, box, color,
            TextFormatFlags.NoPadding | TextFormatFlags.EndEllipsis | TextFormatFlags.SingleLine | extra);
    }

    // Value/label pairs ("48°C / CPU") in a row of cells; spark = recent CPU temperatures next to the first label.
    // card = on its own rounded card (popups); otherwise it sits inside a module (panel)
    public static void DrawStats(Graphics g, string[] stats, Rectangle band, int[] spark, bool card)
    {
        int cells = stats.Length / 2, cw = band.Width / cells;
        if (card) FillRound(g, band, S(14), Card, true);
        using (var p = new Pen(Line))
            for (int i = 1; i < cells; i++) g.DrawLine(p, band.X + i * cw, band.Y + S(10), band.X + i * cw, band.Bottom - S(10));
        for (int i = 0; i < cells; i++)
        {
            int x = band.X + i * cw + S(14);
            DrawText(g, stats[i * 2], RowTitle, Text, new Rectangle(x, band.Y + S(7), cw - S(20), S(20)), TextFormatFlags.Top);
            DrawText(g, stats[i * 2 + 1], Tag, Muted, new Rectangle(x, band.Y + S(30), cw - S(20), S(14)), TextFormatFlags.Top);
        }
        if (spark == null || spark.Length < 2) return;
        var area = new Rectangle(band.X + S(44), band.Y + S(29), cw - S(52), S(12));
        int min = int.MaxValue, max = int.MinValue;
        foreach (int t in spark) { min = Math.Min(min, t); max = Math.Max(max, t); }
        float range = Math.Max(6, max - min);
        var pts = new PointF[spark.Length];
        for (int i = 0; i < spark.Length; i++)
            pts[i] = new PointF(area.Left + area.Width * i / (float)(spark.Length - 1), area.Bottom - area.Height * (spark[i] - min) / range);
        SmoothingMode old = g.SmoothingMode;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (var pen = new Pen(Color.FromArgb(200, On), Math.Max(1f, 1.4f * K))) g.DrawLines(pen, pts);
        g.SmoothingMode = old;
    }

    public static void DrawStats(Graphics g, string[] stats, Rectangle band) { DrawStats(g, stats, band, null, true); }

    // What's on screen in an area, as it is (for the window's anti-aliased corners)
    public static Bitmap Capture(Rectangle screen)
    {
        if (screen.Width <= 0 || screen.Height <= 0) return null;
        Bitmap shot = null;
        try
        {
            shot = new Bitmap(screen.Width, screen.Height, PixelFormat.Format32bppArgb);
            using (Graphics g = Graphics.FromImage(shot)) g.CopyFromScreen(screen.Location, Point.Empty, screen.Size);
            return shot;
        }
        catch
        {
            if (shot != null) shot.Dispose();
            return null;
        }
    }

    // A blurred copy (shrink, then stretch back smoothly)
    public static Bitmap Blur(Bitmap shot)
    {
        if (shot == null) return null;
        Bitmap soft = null;
        try
        {
            int f = Math.Max(4, S(6));
            int sw = Math.Max(1, shot.Width / f), sh = Math.Max(1, shot.Height / f);
            soft = new Bitmap(shot.Width, shot.Height, PixelFormat.Format32bppArgb);
            using (var small = new Bitmap(sw, sh))
            using (var wrap = new ImageAttributes())
            {
                using (Graphics g = Graphics.FromImage(small))
                {
                    g.InterpolationMode = InterpolationMode.HighQualityBilinear;
                    g.DrawImage(shot, 0, 0, sw, sh);
                }
                wrap.SetWrapMode(WrapMode.TileFlipXY); // no dark fringe at the edges
                using (Graphics g = Graphics.FromImage(soft))
                {
                    g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                    g.PixelOffsetMode = PixelOffsetMode.Half;
                    g.DrawImage(small, new Rectangle(0, 0, shot.Width, shot.Height), 0, 0, sw, sh, GraphicsUnit.Pixel, wrap);
                }
            }
            return soft;
        }
        catch
        {
            if (soft != null) soft.Dispose();
            return null;
        }
    }

    static int[] Read(Bitmap b, Rectangle r)
    {
        var px = new int[r.Width * r.Height];
        BitmapData d = b.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        try { for (int y = 0; y < r.Height; y++) Marshal.Copy(d.Scan0 + y * d.Stride, px, y * r.Width, r.Width); }
        finally { b.UnlockBits(d); }
        return px;
    }

    static float Sat(float v) { return v < 0 ? 0 : v > 1 ? 1 : v; }
    static float Smooth(float a, float b, float x) { float t = Sat((x - a) / (b - a)); return t * t * (3 - 2 * t); }

    // Signed distance to a rounded box centred on 0 (half size hx, hy; corner radius r)
    static float Sd(float px, float py, float hx, float hy, float r)
    {
        float qx = Math.Abs(px) - hx + r, qy = Math.Abs(py) - hy + r;
        float ox = Math.Max(qx, 0), oy = Math.Max(qy, 0);
        return (float)Math.Sqrt(ox * ox + oy * oy) + Math.Min(Math.Max(qx, qy), 0) - r;
    }

    // Liquid Glass, drawn once per window size: the Glass app's shader done on the CPU. Clear frosted centre,
    // light bent inward along the rim, a highlight from the top left, a soft halo near the edge, and
    // anti-aliased round corners (pixels outside the shape show what was behind the window).
    // area = where the window sits inside the snapshots. milk < 0 darkens the glass so text stays readable.
    // Bright things behind the glass (a white page) are pressed down to a mid grey, so white and grey text stay readable
    static float Cap(float v) { return v > 105 ? 105 + (v - 105) * 0.25f : v; }

    public static Bitmap Liquid(Bitmap raw, Bitmap soft, Rectangle area, int radius, float milk)
    {
        if (raw == null || soft == null || !new Rectangle(Point.Empty, raw.Size).Contains(area)) return null;
        int w = area.Width, h = area.Height;
        int[] behind = Read(raw, area), frost = Read(soft, area), o = new int[w * h];
        float hx = w / 2f, hy = h / 2f, r = Math.Min(radius, Math.Min(hx, hy));
        float rim = Math.Min(26 * K, Math.Min(hx, hy)), bend = 9 * K, tint = 1 + Math.Min(0, milk);
        float lx = -0.543f, ly = -0.839f; // light from the top left
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++)
            {
                int i = y * w + x;
                float px = x + 0.5f - hx, py = y + 0.5f - hy, d = Sd(px, py, hx, hy, r);
                if (d > 0.5f) { o[i] = behind[i]; continue; }
                int c = frost[i];
                float add = 0;
                if (d > -rim - 2)
                {
                    float nx = Sd(px + 1, py, hx, hy, r) - Sd(px - 1, py, hx, hy, r);
                    float ny = Sd(px, py + 1, hx, hy, r) - Sd(px, py - 1, hx, hy, r);
                    float len = (float)Math.Sqrt(nx * nx + ny * ny) + 1e-5f;
                    nx /= len; ny /= len;
                    float edge = Sat(1 + d / rim), off = bend * Smooth(0, 1, edge) * edge;
                    int sx = Math.Max(0, Math.Min(w - 1, (int)(x - nx * off))), sy = Math.Max(0, Math.Min(h - 1, (int)(y - ny * off)));
                    c = frost[sy * w + sx];
                    float dl = nx * lx + ny * ly, front = Sat(dl), back = Sat(-dl);
                    float lit = front * front + 0.45f * back * back;
                    float e2 = edge * edge;
                    add = (Smooth(-3.5f * K, -0.6f * K, d) * (0.18f + 0.82f * lit) * 0.55f + e2 * e2 * edge * 0.16f) * 255;
                }
                float a = Sat(0.5f - d), cr = Cap(((c >> 16) & 255) * tint) + add, cg = Cap(((c >> 8) & 255) * tint) + add, cb = Cap((c & 255) * tint) + add;
                int bh = behind[i];
                int rr = (int)(Math.Min(255, cr) * a + ((bh >> 16) & 255) * (1 - a));
                int gg = (int)(Math.Min(255, cg) * a + ((bh >> 8) & 255) * (1 - a));
                int bb = (int)(Math.Min(255, cb) * a + (bh & 255) * (1 - a));
                o[i] = unchecked((int)0xFF000000) | (rr << 16) | (gg << 8) | bb;
            }
        var skin = new Bitmap(w, h, PixelFormat.Format32bppArgb);
        BitmapData bd = skin.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);
        try { for (int y = 0; y < h; y++) Marshal.Copy(o, y * w, bd.Scan0 + y * bd.Stride, w); }
        finally { skin.UnlockBits(bd); }
        return skin;
    }
}

// Shared look for the panel, popups and note box: rounded Liquid Glass, slide-in/fade animation and a close (X) button
class RogForm : Form
{
    readonly bool takesFocus;
    readonly System.Windows.Forms.Timer anim = new System.Windows.Forms.Timer { Interval = 15 };
    Bitmap raw, soft, skin;  // what was behind the window, a blurred copy, and the finished glass for the current size
    Rectangle glassArea;     // where on screen the snapshot was taken
    string skinKey;
    int step, targetY;
    bool closing;

    public RogForm(bool takesFocus)
    {
        this.takesFocus = takesFocus;
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        StartPosition = FormStartPosition.Manual;
        BackColor = Ui.Bg;
        DoubleBuffered = true;
        KeyPreview = true;
        Opacity = 0;
        anim.Tick += OnAnim;
        FormClosed += (s, e) => { anim.Stop(); anim.Dispose(); FreeGlass(); };
    }

    // Cleared before they're freed: closing can still repaint once (e.g. the sound page releasing its audio
    // objects lets Windows deliver a paint), and that paint then uses the plain background instead of a
    // freed image ("Parameter is not valid" in errors.log, 11-16)
    void FreeGlass()
    {
        Bitmap a = raw, b = soft, c = skin;
        raw = soft = skin = null;
        skinKey = null;
        if (a != null) a.Dispose();
        if (b != null) b.Dispose();
        if (c != null) c.Dispose();
    }

    // Popups never take focus (they'd pull you out of a game); the panel and note box do
    protected override bool ShowWithoutActivation { get { return !takesFocus; } }

    protected override CreateParams CreateParams
    {
        get
        {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= 0x80 | 0x8; // WS_EX_TOOLWINDOW (no Alt+Tab), WS_EX_TOPMOST
            if (!takesFocus) cp.ExStyle |= 0x08000000; // WS_EX_NOACTIVATE
            return cp;
        }
    }

    // Snapshot of the screen under where this window (or a taller version of it) will be
    protected void CaptureGlass(Rectangle area)
    {
        if (!Ui.Glass) return;
        FreeGlass();
        raw = Ui.Capture(area);
        soft = Ui.Blur(raw);
        glassArea = area;
    }

    public static int Radius { get { return Ui.S(22); } }

    protected void SetShape(Size client)
    {
        ClientSize = client;
        Region old = Region;
        // A pixel larger than the glass: the anti-aliased corner pixels show what was behind the window
        using (GraphicsPath path = Ui.RoundPath(new RectangleF(-1, -1, client.Width + 2, client.Height + 2), Radius + 1)) Region = new Region(path);
        if (old != null) old.Dispose();
    }

    protected IconButton AddCloseButton()
    {
        var x = new IconButton("") { Bounds = new Rectangle(ClientSize.Width - Ui.S(14) - Ui.S(28), Ui.S(12), Ui.S(28), Ui.S(28)) };
        x.Click += (s, e) => OnCloseButton();
        Controls.Add(x);
        return x;
    }

    protected virtual void OnCloseButton() { CloseAnimated(); }

    // Slides up a little while fading in (about 0.15 s)
    public void ShowAnimated()
    {
        targetY = Top;
        Top = targetY + Ui.S(18);
        step = 0;
        Show();
        if (takesFocus) Activate();
        anim.Start();
    }

    // Move to a new height (popups shuffle down when one above them closes)
    public void MoveTo(int y)
    {
        if (anim.Enabled && !closing) targetY = y;
        else Top = y;
    }

    public void CloseAnimated()
    {
        if (closing || IsDisposed) return;
        closing = true;
        step = 0;
        anim.Start();
    }

    void OnAnim(object sender, EventArgs e)
    {
        step++;
        if (closing)
        {
            Opacity = Math.Max(0, 1 - step / 6.0);
            if (step >= 6) { anim.Stop(); Close(); }
            return;
        }
        double t = Math.Min(1, step / 10.0), ease = 1 - Math.Pow(1 - t, 3);
        Opacity = ease;
        Top = targetY + (int)Math.Round(Ui.S(18) * (1 - ease));
        if (t >= 1) anim.Stop();
    }

    protected override void OnPaintBackground(PaintEventArgs e) { } // everything is drawn in PaintFrame

    // The glass (or a plain dark rounded background when Glass background is off)
    protected void PaintFrame(Graphics g)
    {
        int w = ClientSize.Width, h = ClientSize.Height;
        if (raw != null)
        {
            // Built for where the window comes to rest (it slides in from a little lower), kept inside the snapshot
            int top = anim.Enabled && !closing ? targetY : Top;
            int sx = Math.Max(0, Math.Min(Left - glassArea.Left, raw.Width - w));
            int sy = Math.Max(0, Math.Min(top - glassArea.Top, raw.Height - h));
            string key = w + "," + h + "," + sx + "," + sy;
            if (key != skinKey)
            {
                Bitmap old = skin;
                skin = null;
                if (old != null) old.Dispose();
                try { skin = Ui.Liquid(raw, soft, new Rectangle(sx, sy, w, h), Radius, -0.5f); } catch (Exception ex) { Log.Write(ex); }
                skinKey = key;
            }
        }
        if (skin != null) { g.DrawImageUnscaled(skin, 0, 0); return; }
        g.Clear(Color.FromArgb(30, 30, 36));
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (GraphicsPath path = Ui.RoundPath(new RectangleF(0.5f, 0.5f, w - 1, h - 1), Radius))
        using (var rim = new LinearGradientBrush(new Rectangle(0, 0, w, h), Color.FromArgb(110, 255, 255, 255), Color.FromArgb(20, 255, 255, 255), LinearGradientMode.ForwardDiagonal))
        using (var pen = new Pen(rim, Math.Max(1f, Ui.K))) g.DrawPath(pen, path);
        g.SmoothingMode = SmoothingMode.None;
    }

    // Small grey line above the heading (amber for warnings)
    protected static void PaintHeader(Graphics g, string overline, Color overlineColor, string heading, int width)
    {
        int pad = Ui.S(18);
        Ui.DrawText(g, overline, Ui.Overline, overlineColor, new Rectangle(pad, Ui.S(18), width - 2 * pad - Ui.S(100), Ui.S(16)), TextFormatFlags.Top);
        Ui.DrawText(g, heading, Ui.Title, Ui.Text, new Rectangle(pad, Ui.S(36), width - 2 * pad - Ui.S(40), Ui.S(30)), TextFormatFlags.Top);
    }

    // For --render: paints the window, then each control on top of it, the way Windows composes them on screen
    // (DrawToBitmap skips see-through controls)
    public Bitmap Snapshot()
    {
        CreateControl();
        var bmp = new Bitmap(ClientSize.Width, ClientSize.Height);
        using (Graphics g = Graphics.FromImage(bmp)) InvokePaint(this, new PaintEventArgs(g, ClientRectangle));
        // Each control on its own canvas that starts with what's behind it (as on screen), then placed on top.
        // (Visible is false for every control while the window is off screen, so it isn't checked.)
        for (int i = Controls.Count - 1; i >= 0; i--)
        {
            Control c = Controls[i];
            using (var piece = new Bitmap(c.Width, c.Height))
            {
                if (c is TextBox) c.DrawToBitmap(piece, new Rectangle(Point.Empty, c.Size));
                else
                    using (Graphics pg = Graphics.FromImage(piece))
                    {
                        pg.DrawImage(bmp, new Rectangle(Point.Empty, c.Size), c.Bounds, GraphicsUnit.Pixel);
                        InvokePaint(c, new PaintEventArgs(pg, new Rectangle(Point.Empty, c.Size)));
                    }
                using (Graphics g = Graphics.FromImage(bmp)) g.DrawImage(piece, c.Location);
            }
        }
        return bmp;
    }
}

// Base for everything clickable: hover state, hand cursor, and a see-through background so the glass shows
class HoverControl : Control
{
    protected bool Hover;

    public HoverControl()
    {
        SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer |
                 ControlStyles.ResizeRedraw | ControlStyles.SupportsTransparentBackColor, true);
        BackColor = Color.Transparent;
        Cursor = Cursors.Hand;
    }

    protected override void OnMouseEnter(EventArgs e) { Hover = true; Invalidate(); base.OnMouseEnter(e); }
    protected override void OnMouseLeave(EventArgs e) { Hover = false; Invalidate(); base.OnMouseLeave(e); }

    // Rounded glass card; lighter on hover, lighter still when it's the active one
    protected void PaintCard(Graphics g, bool active, int radius)
    {
        Ui.FillRound(g, ClientRectangle, radius, active ? Ui.CardOn : Hover ? Ui.CardHover : Ui.Card, true);
    }
}

class Choice
{
    public string Glyph, Title, Desc;
    public bool IsCurrent;   // the mode that is already active
    public string Estimate;  // battery time left in this mode, or null
    public Action Run;
    public Choice(string glyph, string title, string desc, bool isCurrent, Action run)
    { Glyph = glyph; Title = title; Desc = desc; IsCurrent = isCurrent; Run = run; }
}

// Full-width choice row in popups (number key on the right)
class OptionRow : HoverControl
{
    readonly Choice choice;
    readonly int number;

    public OptionRow(Choice choice, int number)
    {
        this.choice = choice;
        this.number = number;
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        PaintCard(g, false, Ui.S(14));
        int c = Ui.S(36);
        Ui.Circle(g, new Rectangle(Ui.S(12), (Height - c) / 2, c, c), choice.Glyph, Ui.Icon, choice.IsCurrent, Hover);

        int tx = Ui.S(60), keyBox = Ui.S(22), keyLeft = Width - Ui.S(14) - keyBox, textRight = keyLeft - Ui.S(10);
        if (choice.Estimate != null)
        {
            int ew = Ui.S(64);
            Ui.DrawText(g, choice.Estimate, Ui.RowTitle, Ui.Text, new Rectangle(textRight - ew, Ui.S(13), ew, Ui.S(20)), TextFormatFlags.Right | TextFormatFlags.Top);
            Ui.DrawText(g, "left", Ui.TileSub, Ui.Muted, new Rectangle(textRight - ew, Ui.S(35), ew, Ui.S(16)), TextFormatFlags.Right | TextFormatFlags.Top);
            textRight -= ew + Ui.S(8);
        }
        Ui.DrawText(g, choice.Title, Ui.RowTitle, Ui.Text, new Rectangle(tx, Ui.S(11), textRight - tx, Ui.S(22)), TextFormatFlags.Top);
        if (choice.IsCurrent)
        {
            int tw = TextRenderer.MeasureText(g, choice.Title, Ui.RowTitle, Size.Empty, TextFormatFlags.NoPadding).Width;
            ActiveTag.Draw(g, tx + tw + Ui.S(8), Ui.S(13));
        }
        Ui.DrawText(g, choice.Desc, Ui.RowDesc, Ui.Muted, new Rectangle(tx, Ui.S(35), textRight - tx, Ui.S(20)), TextFormatFlags.Top);

        if (number <= 0) return; // 0 = no key works here (popups never take focus)
        var key = new Rectangle(keyLeft, (Height - keyBox) / 2, keyBox, keyBox);
        Ui.FillRound(g, key, Ui.S(6), Hover ? Ui.CardOn : Ui.Card, true);
        Ui.DrawText(g, number.ToString(), Ui.Key, Hover ? Ui.Text : Ui.Muted, key, TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
    }
}

// "● Active": the only place the mode colour shows
static class ActiveTag
{
    public static void Draw(Graphics g, int x, int y)
    {
        Size ts = TextRenderer.MeasureText(g, "Active", Ui.Tag, Size.Empty, TextFormatFlags.NoPadding);
        int dot = Ui.S(6);
        var box = new Rectangle(x, y, ts.Width + dot + Ui.S(16), ts.Height + Ui.S(6));
        Ui.FillRound(g, box, box.Height / 2, Ui.CardOn, false);
        Ui.Dot(g, box.X + Ui.S(6), box.Y + (box.Height - dot) / 2, dot, Ui.Accent);
        Ui.DrawText(g, "Active", Ui.Tag, Ui.Text, new Rectangle(box.X + dot + Ui.S(10), box.Y, ts.Width + Ui.S(4), box.Height), TextFormatFlags.VerticalCenter);
    }
}

// One mode in the panel's Modes module: round icon, name, and a short line under it
class ModeRow : HoverControl
{
    readonly Choice choice;

    public ModeRow(Choice choice) { this.choice = choice; }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        bool on = choice.IsCurrent;
        if (Hover) Ui.FillRound(g, ClientRectangle, Ui.S(12), Ui.Card, false);
        int c = Ui.S(32), cy = (Height - c) / 2, tx = Ui.S(8) + c + Ui.S(10);
        Ui.Circle(g, new Rectangle(Ui.S(8), cy, c, c), choice.Glyph, Ui.TileIcon, on, Hover);
        Ui.DrawText(g, choice.Title, Ui.MenuBold, Ui.Text, new Rectangle(tx, Height / 2 - Ui.S(17), Width - tx - Ui.S(18), Ui.S(18)), TextFormatFlags.Top);
        if (on)
        {
            int tw = Math.Min(Width - tx - Ui.S(18), TextRenderer.MeasureText(g, choice.Title, Ui.MenuBold, Size.Empty, TextFormatFlags.NoPadding).Width);
            Ui.Dot(g, tx + tw + Ui.S(6), Height / 2 - Ui.S(11), Ui.S(6), Ui.Accent);
        }
        string sub = choice.Estimate != null ? choice.Estimate + " left" : on ? "Active" : Short(choice.Desc);
        Ui.DrawText(g, sub, Ui.TileSub, Ui.Muted, new Rectangle(tx, Height / 2 + Ui.S(2), Width - tx - Ui.S(6), Ui.S(16)), TextFormatFlags.Top);
    }

    // "Quiet fans · RTX off · browsing" -> "Quiet fans"
    static string Short(string desc)
    {
        if (desc == null) return "";
        int i = desc.IndexOf(" · ", StringComparison.Ordinal);
        return i > 0 ? desc.Substring(0, i) : desc;
    }
}

// Small icon-only button (USB-C charging in popups); its description shows in the footer on hover
class ChipButton : HoverControl
{
    readonly Choice choice;
    public event EventHandler HoverChanged;
    public bool Hovered { get { return Hover; } }

    public ChipButton(Choice choice) { this.choice = choice; }

    protected override void OnMouseEnter(EventArgs e) { base.OnMouseEnter(e); if (HoverChanged != null) HoverChanged(this, EventArgs.Empty); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); if (HoverChanged != null) HoverChanged(this, EventArgs.Empty); }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        Ui.FillRound(g, ClientRectangle, Ui.S(8), Hover ? Ui.CardOn : Ui.Card, true);
        Ui.DrawText(g, choice.Glyph, Ui.SmallIcon, Hover ? Ui.Text : Ui.Muted, new Rectangle(0, 0, Width, Height),
            TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
    }
}

class IconButton : HoverControl
{
    readonly string glyph;

    public IconButton(string glyph) { this.glyph = glyph; }

    protected override void OnPaint(PaintEventArgs e)
    {
        if (Hover) Ui.FillRound(e.Graphics, ClientRectangle, Height / 2, Ui.CardHover, false);
        Ui.DrawText(e.Graphics, glyph, Ui.SmallIcon, Hover ? Ui.Text : Ui.Muted, ClientRectangle,
            TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
    }
}

class PickerForm : RogForm
{
    public int TimeoutMs = 15000;
    public string IdleText;      // footer when no row is the active mode, e.g. "Closing" -> "Closing in 12s"
    public Choice TimeoutChoice; // what happens if the countdown runs out (default: nothing)
    public string Group;         // a new popup in the same group replaces this one (e.g. "Cleaning up…" -> "Done")
    readonly string overline, heading;
    readonly Color? overlineColor; // amber for warnings; otherwise grey
    readonly Choice[] choices;
    readonly Choice chipChoice;
    readonly ChipButton chip;
    readonly string[] stats; // value, label pairs shown in a band under the heading
    readonly System.Windows.Forms.Timer tick = new System.Windows.Forms.Timer { Interval = 1000 };
    int elapsedMs;
    bool done;

    public PickerForm(string overline, string heading, Choice[] choices, Choice chipChoice) : this(overline, heading, choices, chipChoice, null, null) { }

    public PickerForm(string overline, string heading, Choice[] choices, Choice chipChoice, Color? overlineColor, string[] stats) : base(false)
    {
        this.overline = overline;
        this.heading = heading;
        this.choices = choices;
        this.chipChoice = chipChoice;
        this.overlineColor = overlineColor;
        this.stats = stats;

        int w = Ui.S(420), pad = Ui.S(14), rowH = Ui.S(64), gap = Ui.S(8), top = Ui.S(78) + (stats != null ? Ui.S(58) : 0);
        int h = top + choices.Length * (rowH + gap) - gap + Ui.S(50);
        SetShape(new Size(w, h));
        Rectangle wa = Screen.PrimaryScreen.WorkingArea;
        Location = new Point(wa.Right - w - Ui.S(16), wa.Bottom - h - Ui.S(16));

        for (int i = 0; i < choices.Length; i++)
        {
            Choice c = choices[i];
            var row = new OptionRow(c, 0) { Bounds = new Rectangle(pad, top + i * (rowH + gap), w - 2 * pad, rowH) };
            row.Click += (s, e) => Pick(c);
            Controls.Add(row);
        }
        if (chipChoice != null)
        {
            chip = new ChipButton(chipChoice) { Bounds = new Rectangle(w - pad - Ui.S(8) - Ui.S(26), h - Ui.S(39), Ui.S(26), Ui.S(26)) };
            chip.Click += (s, e) => Pick(chipChoice);
            chip.HoverChanged += (s, e) => Invalidate(new Rectangle(0, h - Ui.S(46), w, Ui.S(46)));
            Controls.Add(chip);
        }
        AddCloseButton();
        tick.Tick += OnTick;
        FormClosed += (s, e) => { tick.Stop(); tick.Dispose(); };
    }

    // --render: the same snapshot, without showing the popup
    public void PreviewGlass() { CaptureGlass(Bounds); }

    // Takes the snapshot for the glass where it will appear, then slides in
    public void Present()
    {
        CaptureGlass(Bounds);
        ShowAnimated();
        tick.Start();
    }

    protected override void OnCloseButton() { Pick(null); }

    Choice Current()
    {
        foreach (Choice c in choices) if (c.IsCurrent) return c;
        return null;
    }

    void OnTick(object sender, EventArgs e)
    {
        // Countdown pauses while the mouse is over the popup
        if (!ClientRectangle.Contains(PointToClient(Cursor.Position))) elapsedMs += tick.Interval;
        if (elapsedMs >= TimeoutMs) { Pick(TimeoutChoice); return; }
        Invalidate(new Rectangle(0, ClientSize.Height - Ui.S(46), ClientSize.Width, Ui.S(46)));
    }

    // null = change nothing
    public void Pick(Choice c)
    {
        if (done) return;
        done = true;
        tick.Stop();
        if (c == null) { CloseAnimated(); return; }
        Hide();
        try { c.Run(); }
        finally { Close(); } // even if the choice fails: a popup left open (hidden) would silence every later alert
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        int w = ClientSize.Width, h = ClientSize.Height, pad = Ui.S(18);
        PaintFrame(g);
        PaintHeader(g, overline, overlineColor ?? Ui.Muted, heading, w);
        if (stats != null) Ui.DrawStats(g, stats, new Rectangle(Ui.S(14), Ui.S(76), w - 2 * Ui.S(14), Ui.S(48)));

        string footer;
        Color footerColor = Ui.Muted;
        if (chip != null && chip.Hovered) { footer = chipChoice.Desc; footerColor = Ui.Text; }
        else
        {
            int secs = (int)Math.Ceiling((TimeoutMs - elapsedMs) / 1000.0);
            Choice cur = Current();
            footer = (cur != null ? "Keeping " + cur.Title : IdleText ?? "Keeping current mode") + " in " + secs + "s";
        }
        int footerRight = chip != null ? chip.Left - Ui.S(8) : w - pad;
        Ui.DrawText(g, footer, Ui.Footer, footerColor, new Rectangle(pad, h - Ui.S(38), footerRight - pad, Ui.S(24)), TextFormatFlags.VerticalCenter);
    }
}

// ---- Control panel (tray left-click) ----

// Quick action: round icon, name, live status underneath; Tooltip explains it on hover
class Tile : HoverControl
{
    readonly string glyph, title;
    readonly Func<string> status;
    readonly Func<bool> active;
    public string Tooltip;
    public string Title { get { return title; } }

    public Tile(string glyph, string title, Func<string> status, Func<bool> active, Action run)
    {
        this.glyph = glyph;
        this.title = title;
        this.status = status;
        this.active = active;
        Click += (s, e) => run();
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        bool on = active();
        PaintCard(g, false, Ui.S(16));
        int c = Ui.S(30), pad = Ui.S(10);
        bool narrow = Width < Ui.S(80);
        var flags = narrow ? TextFormatFlags.HorizontalCenter : TextFormatFlags.Left;
        int cx = narrow ? (Width - c) / 2 : pad, tx = narrow ? Ui.S(3) : pad, tw = Width - 2 * tx;
        Ui.Circle(g, new Rectangle(cx, Ui.S(10), c, c), glyph, Ui.TileIcon, on, Hover);
        Ui.DrawText(g, title, narrow ? Ui.Overline : Ui.MenuBold, Ui.Text, new Rectangle(tx, Ui.S(46), tw, Ui.S(17)), flags | TextFormatFlags.Top);
        Ui.DrawText(g, status(), Ui.TileSub, Ui.Muted, new Rectangle(tx, Ui.S(63), tw, Ui.S(15)), flags | TextFormatFlags.Top);
    }
}

class ToggleSpec
{
    public string Title, Desc;
    public Func<bool> Get;
    public Action<bool> Set;
    public ToggleSpec(string title, string desc, Func<bool> get, Action<bool> set) { Title = title; Desc = desc; Get = get; Set = set; }
}

// Settings line with an on/off switch
class ToggleRow : HoverControl
{
    readonly ToggleSpec spec;
    bool on;
    public bool Last; // no line under the last row of a group

    public ToggleRow(ToggleSpec spec)
    {
        this.spec = spec;
        on = Read();
        Click += (s, e) =>
        {
            try { spec.Set(!on); } catch { }
            on = Read();
            Invalidate();
        };
    }

    bool Read() { try { return spec.Get(); } catch { return false; } }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        if (Hover) Ui.FillRound(g, ClientRectangle, Ui.S(10), Ui.Card, false);
        int sw = Ui.S(36), sh = Ui.S(20), sx = Width - sw - Ui.S(12), sy = (Height - sh) / 2;
        Ui.DrawText(g, spec.Title, Ui.MenuBold, Ui.Text, new Rectangle(Ui.S(12), Ui.S(7), sx - Ui.S(20), Ui.S(20)), TextFormatFlags.Top);
        Ui.DrawText(g, spec.Desc, Ui.RowDesc, Ui.Muted, new Rectangle(Ui.S(12), Ui.S(27), sx - Ui.S(20), Ui.S(18)), TextFormatFlags.Top);
        if (!Last) using (var p = new Pen(Ui.Line)) g.DrawLine(p, Ui.S(12), Height - 1, Width - Ui.S(12), Height - 1);

        Ui.FillRound(g, new Rectangle(sx, sy, sw, sh), sh / 2, on ? Ui.On : Ui.CardOn, false);
        int k = sh - Ui.S(4), kx = on ? sx + sw - k - Ui.S(2) : sx + Ui.S(2);
        Ui.Dot(g, kx, sy + Ui.S(2), k, on ? Ui.Ink : Color.FromArgb(225, 255, 255, 255));
    }
}

class VolumeLine
{
    public string Name;
    public Func<float> Get;
    public Action<float> Set;
}

// Name, slider and percentage (Volume page), or one big pill slider (Pill, the panel's Sound module).
// Click or drag the slider; the mouse wheel moves it 5% at a time.
class VolumeRow : HoverControl
{
    readonly VolumeLine line;
    float level;
    bool dragging;
    public bool Pill, Last;

    public VolumeRow(VolumeLine line)
    {
        this.line = line;
        SetStyle(ControlStyles.Selectable, true);
        Reread();
    }

    // The volume can change outside the panel (volume keys): read it again unless a drag is setting it
    void Reread()
    {
        if (dragging) return;
        try { level = Math.Max(0, Math.Min(1, line.Get())); } catch { }
    }

    Rectangle Track()
    {
        if (Pill) return ClientRectangle;
        int left = Ui.S(150), right = Width - Ui.S(58);
        return new Rectangle(left, Height / 2 - Ui.S(3), right - left, Ui.S(6));
    }

    void SetLevel(float v)
    {
        level = Math.Max(0, Math.Min(1, v));
        try { line.Set(level); } catch { }
        Invalidate();
    }

    void SetFromX(int x) { Rectangle t = Track(); SetLevel((float)(x - t.Left) / t.Width); }

    protected override void OnMouseEnter(EventArgs e) { Focus(); base.OnMouseEnter(e); }
    protected override void OnMouseDown(MouseEventArgs e) { dragging = true; Capture = true; SetFromX(e.X); base.OnMouseDown(e); }
    protected override void OnMouseMove(MouseEventArgs e) { if (dragging) SetFromX(e.X); base.OnMouseMove(e); }
    protected override void OnMouseUp(MouseEventArgs e) { dragging = false; Capture = false; base.OnMouseUp(e); }
    protected override void OnMouseWheel(MouseEventArgs e) { Reread(); SetLevel(level + Math.Sign(e.Delta) * 0.05f); base.OnMouseWheel(e); }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        Rectangle t = Track();
        Reread();
        if (Pill)
        {
            // White fill grows from the left inside a glass pill; the speaker glyph sits on it
            Ui.FillRound(g, t, t.Height / 2, Hover ? Ui.CardHover : Ui.CardOn, false);
            int fw = Math.Max(t.Height, (int)(t.Width * level));
            Ui.FillRound(g, new Rectangle(t.X, t.Y, fw, t.Height), t.Height / 2, Ui.On, false);
            string glyph = level <= 0.001f ? "" : "";
            Ui.DrawText(g, glyph, Ui.SmallIcon, Ui.Ink, new Rectangle(t.X + Ui.S(4), t.Y, t.Height, t.Height), TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
            return;
        }
        if (Hover) Ui.FillRound(g, ClientRectangle, Ui.S(10), Ui.Card, false);
        Ui.DrawText(g, line.Name, Ui.MenuBold, Ui.Text, new Rectangle(Ui.S(12), 0, t.Left - Ui.S(22), Height), TextFormatFlags.VerticalCenter);
        Ui.FillRound(g, t, t.Height / 2, Ui.CardOn, false);
        Ui.FillRound(g, new Rectangle(t.Left, t.Top, Math.Max(t.Height, (int)(t.Width * level)), t.Height), t.Height / 2, Ui.On, false);
        int k = Ui.S(14), kx = t.Left + (int)(t.Width * level) - k / 2;
        Ui.Dot(g, kx, Height / 2 - k / 2, k, Color.White);
        Ui.DrawText(g, (int)Math.Round(level * 100) + "%", Ui.RowDesc, Ui.Muted, new Rectangle(t.Right + Ui.S(10), 0, Ui.S(40), Height),
            TextFormatFlags.Right | TextFormatFlags.VerticalCenter);
        if (!Last) using (var p = new Pen(Ui.Line)) g.DrawLine(p, Ui.S(12), Height - 1, Width - Ui.S(12), Height - 1);
    }
}

// One half of the Alerts | System switch
class TabButton : HoverControl
{
    readonly string text;
    readonly bool selected;

    public TabButton(string text, bool selected)
    {
        this.text = text;
        this.selected = selected;
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        if (selected || Hover) Ui.FillRound(e.Graphics, ClientRectangle, Height / 2, selected ? Ui.CardOn : Ui.Card, false);
        Ui.DrawText(e.Graphics, text, Ui.MenuBold, selected || Hover ? Ui.Text : Ui.Muted, ClientRectangle,
            TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
    }
}

// What the panel shows; ModePicker fills it in
class PanelModel
{
    public Func<string> Overline, Heading, Footer;
    public Func<string[]> Stats;
    public Func<int[]> TempHistory;   // recent CPU temperatures for the sparkline
    public Func<string[]> Chips;      // what's switched on right now ("Staying awake", "2 pinned")
    public Func<int> Battery;         // %
    public Func<bool> Charging;
    public Func<Choice[]> Modes;
    public Func<Choice> Chip;
    public Func<Tile[]> Tiles;
    public Func<ToggleSpec[]> Alerts, Tweaks;
    public Func<VolumeLine> Master;   // the Sound module's slider
    public Func<VolumeLine[]> Sound;  // the volume page: overall volume, then each app
    public Func<string> OutputName;
    public Action SoundClosed;        // lets go of the app volume objects
    public Action OpenMixer;          // Windows' own per-app volume mixer
    public Action FixSound;           // restarts Windows audio
    public Action<Action> CloseThen;  // closes the panel, then runs the action (which may show a popup)
}

// Control Center, laid out like macOS: Modes module and the four main actions on top, Sound, Battery,
// then the smaller tools. The gear opens Settings, the arrow in Sound opens Volume, X or Esc closes.
// Closes when you click anywhere else.
class ControlPanel : RogForm
{
    public static DateTime LastClosed;
    static readonly string[] BigTiles = { "Stay awake", "Full charge", "Optimize", "Wi-Fi fix" };
    readonly PanelModel model;
    readonly System.Windows.Forms.Timer refresh = new System.Windows.Forms.Timer { Interval = 2000 };
    readonly System.Windows.Forms.Timer pulse = new System.Windows.Forms.Timer { Interval = 60 }; // charging animation
    readonly ToolTip tips = new ToolTip { OwnerDraw = true, InitialDelay = 450, ReshowDelay = 100 };
    readonly List<Rectangle> modules = new List<Rectangle>(); // rounded glass cards drawn behind groups
    string view, overline, heading, footer, output;
    string[] stats, chips;
    int[] temps;
    int battery;
    Rectangle batteryBox, soundBox;
    bool charging;
    double phase;
    Choice[] modes;

    public ControlPanel(PanelModel model, string firstView) : base(true)
    {
        this.model = model;
        Rectangle wa = Screen.PrimaryScreen.WorkingArea;
        int w = Ui.S(420);
        // One snapshot of the whole column the panel can occupy, so switching pages keeps the glass
        CaptureGlass(new Rectangle(wa.Right - w - Ui.S(12), wa.Top, w, wa.Height - Ui.S(12)));
        tips.Popup += (s, e) =>
        {
            Size t = TextRenderer.MeasureText(tips.GetToolTip(e.AssociatedControl), Ui.RowDesc);
            e.ToolTipSize = new Size(t.Width + Ui.S(16), t.Height + Ui.S(10));
        };
        tips.Draw += (s, e) =>
        {
            e.Graphics.Clear(Color.FromArgb(40, 40, 48));
            using (var p = new Pen(Color.FromArgb(70, 70, 80))) e.Graphics.DrawRectangle(p, 0, 0, e.Bounds.Width - 1, e.Bounds.Height - 1);
            TextRenderer.DrawText(e.Graphics, e.ToolTipText, Ui.RowDesc, e.Bounds, Ui.Text,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
        };
        refresh.Tick += (s, e) => Refresh2s();
        pulse.Tick += (s, e) =>
        {
            phase += 0.12;
            Invalidate(BatteryBar());
        };
        Deactivate += (s, e) => CloseAnimated();
        FormClosed += (s, e) =>
        {
            refresh.Stop(); refresh.Dispose();
            pulse.Stop(); pulse.Dispose();
            tips.Dispose();
            model.SoundClosed();
            LastClosed = DateTime.UtcNow;
        };
        ShowView(firstView);
    }

    protected override void OnShown(EventArgs e) { base.OnShown(e); refresh.Start(); }

    // Repaints the tiles (e.g. when folder sizes finish counting in the background)
    public void RefreshTiles()
    {
        foreach (Control c in Controls) if (c is Tile) c.Invalidate();
    }

    void Refresh2s()
    {
        if (view != "home") return;
        string[] newChips = model.Chips();
        if (newChips.Length > 0 != chips.Length > 0) { ShowView("home"); return; } // the chips row appears or goes
        // The mode rows hold their choices: rebuild when the active mode or the power source (AC/battery list) changed
        Choice[] nowModes = model.Modes();
        bool same = nowModes.Length == modes.Length;
        for (int i = 0; same && i < nowModes.Length; i++) same = nowModes[i].Title == modes[i].Title && nowModes[i].IsCurrent == modes[i].IsCurrent;
        if (!same) { ShowView("home"); return; }
        chips = newChips;
        stats = model.Stats();
        temps = model.TempHistory();
        overline = model.Overline();
        heading = model.Heading();
        footer = model.Footer();
        battery = model.Battery();
        bool nowCharging = model.Charging();
        if (nowCharging != charging) { charging = nowCharging; if (charging) pulse.Start(); else pulse.Stop(); }
        Invalidate(true); // everything (tiles, sound, battery)
    }

    Rectangle BatteryBar()
    {
        return new Rectangle(batteryBox.X + Ui.S(14), batteryBox.Y + Ui.S(36), batteryBox.Width - Ui.S(28), Ui.S(6));
    }

    IconButton HeaderButton(string glyph, int slot, string tip, EventHandler click)
    {
        int w = Ui.S(420);
        var b = new IconButton(glyph) { Bounds = new Rectangle(w - Ui.S(14) - Ui.S(28) * (slot + 1) - Ui.S(4) * slot, Ui.S(12), Ui.S(28), Ui.S(28)) };
        b.Click += click;
        tips.SetToolTip(b, tip);
        Controls.Add(b);
        return b;
    }

    public void ShowView(string v)
    {
        view = v;
        SuspendLayout();
        var old = new List<Control>();
        foreach (Control c in Controls) old.Add(c);
        Controls.Clear();
        foreach (Control c in old) c.Dispose();
        tips.RemoveAll();
        modules.Clear();
        pulse.Stop();

        int w = Ui.S(420), pad = Ui.S(14), gap = Ui.S(10), inner = w - 2 * pad, y;
        bool home = v == "home", sound = v == "sound";
        output = model.OutputName();
        overline = home ? model.Overline() : sound ? "SOUND" + (output != null ? " · " + output.ToUpperInvariant() : "") : "MODE PICKER";
        heading = home ? model.Heading() : sound ? "Volume" : "Settings";
        footer = home ? model.Footer() : sound ? "Apps show up here once they've played sound" : null;
        if (!sound) model.SoundClosed();

        HeaderButton("", 0, "Close (Esc)", (s, e) => CloseAnimated());
        HeaderButton(home ? "" : "", 1, home ? "Settings" : "Back", (s, e) => ShowView(home ? "alerts" : "home"));

        if (home)
        {
            battery = model.Battery();
            charging = model.Charging();
            if (charging) pulse.Start();
            y = Ui.S(50);

            // Row 1: Modes module (left) and the four main actions (right, 2 x 2)
            int half = (inner - gap) / 2, tw = (half - gap) / 2, th = Ui.S(82), rowH = 2 * th + gap;
            var modesBox = new Rectangle(pad, y, half, rowH);
            modules.Add(modesBox);
            modes = model.Modes();
            var rows = new List<Choice>(modes);
            Choice usb = model.Chip();
            if (usb != null) rows.Add(usb);
            int mh = Math.Min(Ui.S(52), (rowH - Ui.S(12)) / rows.Count), my = y + (rowH - mh * rows.Count) / 2;
            foreach (Choice c in rows)
            {
                Choice pick = c;
                var r = new ModeRow(c) { Bounds = new Rectangle(pad + Ui.S(6), my, half - Ui.S(12), mh) };
                r.Click += (s, e) => model.CloseThen(pick.Run);
                tips.SetToolTip(r, c.Desc);
                Controls.Add(r);
                my += mh;
            }
            var big = new List<Tile>();
            var small = new List<Tile>();
            foreach (Tile t in model.Tiles()) (Array.IndexOf(BigTiles, t.Title) >= 0 ? big : small).Add(t);
            for (int i = 0; i < big.Count; i++)
                AddTile(big[i], new Rectangle(pad + half + gap + (i % 2) * (tw + gap), y + (i / 2) * (th + gap), tw, th));
            y += rowH + gap;

            // Sound: volume pill; the arrow opens the Volume page (per-app mixer, Fix audio)
            soundBox = new Rectangle(pad, y, inner, Ui.S(80));
            modules.Add(soundBox);
            var more = new IconButton("") { Bounds = new Rectangle(soundBox.Right - Ui.S(8) - Ui.S(28), y + Ui.S(6), Ui.S(28), Ui.S(28)) };
            more.Click += (s, e) => ShowView("sound");
            tips.SetToolTip(more, "Volume mixer and Fix audio");
            Controls.Add(more);
            Controls.Add(new VolumeRow(model.Master()) { Pill = true, Bounds = new Rectangle(pad + Ui.S(14), y + Ui.S(38), inner - Ui.S(28), Ui.S(28)) });
            y += soundBox.Height + gap;

            // Battery: status line, bar, live stats, what's switched on
            chips = model.Chips();
            stats = model.Stats();
            temps = model.TempHistory();
            batteryBox = new Rectangle(pad, y, inner, Ui.S(106) + (chips.Length > 0 ? Ui.S(30) : 0));
            modules.Add(batteryBox);
            y += batteryBox.Height + gap;

            // The smaller tools in one row
            int sw = (inner - (small.Count - 1) * gap) / Math.Max(1, small.Count);
            for (int i = 0; i < small.Count; i++) AddTile(small[i], new Rectangle(pad + i * (sw + gap), y, sw, th));
            y += th + Ui.S(42);
        }
        else if (sound)
        {
            y = Ui.S(80);
            VolumeLine[] lines = model.Sound();
            var box = new Rectangle(pad, y, inner, lines.Length * Ui.S(44) + Ui.S(8));
            modules.Add(box);
            y += Ui.S(4);
            for (int i = 0; i < lines.Length; i++)
            {
                Controls.Add(new VolumeRow(lines[i]) { Last = i == lines.Length - 1, Bounds = new Rectangle(pad + Ui.S(4), y, inner - Ui.S(8), Ui.S(44)) });
                y += Ui.S(44);
            }
            y = box.Bottom + gap;
            // Windows' own per-app mixer (this Windows version doesn't let other apps change an app's volume)
            var mixer = new OptionRow(new Choice("", "Per-app volume", "Opens Windows' volume mixer", false, model.OpenMixer), 1)
                { Bounds = new Rectangle(pad, y, inner, Ui.S(64)) };
            mixer.Click += (s, e) => model.CloseThen(model.OpenMixer);
            Controls.Add(mixer);
            y += Ui.S(64) + Ui.S(8);
            var fix = new OptionRow(new Choice("", "Fix audio", "For crackling, distortion or no sound", false, model.FixSound), 2)
                { Bounds = new Rectangle(pad, y, inner, Ui.S(64)) };
            fix.Click += (s, e) => model.CloseThen(model.FixSound);
            Controls.Add(fix);
            y += Ui.S(64);
            if (lines.Length <= 1 && Audio.SessionsSeen > 0) footer = "Windows blocks per-app sliders here, so its mixer is used";
            y += Ui.S(48);
        }
        else
        {
            y = Ui.S(80);
            // Alerts | System, as one segmented switch
            var seg = new Rectangle(pad, y, Ui.S(200), Ui.S(32));
            modules.Add(seg);
            var alerts = new TabButton("Alerts", v == "alerts") { Bounds = new Rectangle(seg.X + Ui.S(3), seg.Y + Ui.S(3), Ui.S(97), Ui.S(26)) };
            var system = new TabButton("System", v == "system") { Bounds = new Rectangle(seg.X + Ui.S(100), seg.Y + Ui.S(3), Ui.S(97), Ui.S(26)) };
            alerts.Click += (s, e) => ShowView("alerts");
            system.Click += (s, e) => ShowView("system");
            Controls.Add(alerts);
            Controls.Add(system);
            y = seg.Bottom + gap;
            ToggleSpec[] specs = v == "alerts" ? model.Alerts() : model.Tweaks();
            var box = new Rectangle(pad, y, inner, specs.Length * Ui.S(50) + Ui.S(8));
            modules.Add(box);
            y += Ui.S(4);
            for (int i = 0; i < specs.Length; i++)
            {
                Controls.Add(new ToggleRow(specs[i]) { Last = i == specs.Length - 1, Bounds = new Rectangle(pad + Ui.S(4), y, inner - Ui.S(8), Ui.S(50)) });
                y += Ui.S(50);
            }
            y = box.Bottom + Ui.S(14);
        }

        SetShape(new Size(w, y));
        Rectangle wa = Screen.PrimaryScreen.WorkingArea;
        Location = new Point(wa.Right - w - Ui.S(12), wa.Bottom - y - Ui.S(12));
        ResumeLayout();
        Invalidate(true);
    }

    void AddTile(Tile t, Rectangle r)
    {
        t.Bounds = r;
        Controls.Add(t);
        if (!string.IsNullOrEmpty(t.Tooltip)) tips.SetToolTip(t, t.Tooltip);
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        int n = e.KeyCode - Keys.D1;
        if (e.KeyCode == Keys.Escape) { if (view == "home") CloseAnimated(); else ShowView("home"); }
        else if (view == "home" && n >= 0 && n < modes.Length) { Choice c = modes[n]; model.CloseThen(c.Run); }
        else if (view == "sound" && n == 0) model.CloseThen(model.OpenMixer);
        else if (view == "sound" && n == 1) model.CloseThen(model.FixSound);
        base.OnKeyDown(e);
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics g = e.Graphics;
        int w = ClientSize.Width, h = ClientSize.Height, pad = Ui.S(18);
        PaintFrame(g);
        foreach (Rectangle m in modules) Ui.FillRound(g, m, Ui.S(18), Ui.Card, true);
        if (view != "home")
        {
            PaintHeader(g, overline, Ui.Muted, heading, w);
            if (footer != null)
                Ui.DrawText(g, footer, Ui.Footer, Ui.Muted, new Rectangle(pad, h - Ui.S(36), w - 2 * pad - Ui.S(20), Ui.S(22)), TextFormatFlags.VerticalCenter);
            return;
        }

        // Header: the active mode with its colour dot
        int dot = Ui.S(8);
        Ui.Dot(g, pad, Ui.S(26) - dot / 2, dot, Ui.Accent);
        Ui.DrawText(g, heading, Ui.RowTitle, Ui.Text, new Rectangle(pad + dot + Ui.S(8), Ui.S(14), w - 2 * pad - Ui.S(90), Ui.S(24)), TextFormatFlags.VerticalCenter);

        // Sound module title
        Ui.DrawText(g, "Sound", Ui.MenuBold, Ui.Text, new Rectangle(soundBox.X + Ui.S(14), soundBox.Y + Ui.S(12), Ui.S(60), Ui.S(18)), TextFormatFlags.Top);
        if (output != null)
            Ui.DrawText(g, output, Ui.TileSub, Ui.Muted, new Rectangle(soundBox.X + Ui.S(70), soundBox.Y + Ui.S(14), soundBox.Width - Ui.S(120), Ui.S(16)), TextFormatFlags.Top);

        // Battery module: status line, bar (amber when low, pulses while charging), stats, chips
        Ui.DrawText(g, overline, Ui.MenuBold, Ui.Text, new Rectangle(batteryBox.X + Ui.S(14), batteryBox.Y + Ui.S(12), batteryBox.Width - Ui.S(28), Ui.S(18)), TextFormatFlags.Top);
        Rectangle bar = BatteryBar();
        Ui.FillRound(g, bar, bar.Height / 2, Ui.CardOn, false);
        Color fill = battery <= 20 ? Ui.Amber : Ui.On;
        if (charging) fill = Color.FromArgb((int)(170 + 85 * Math.Sin(phase)), fill);
        int bw = bar.Width * Math.Max(0, Math.Min(100, battery)) / 100;
        if (bw > 0) Ui.FillRound(g, new Rectangle(bar.X, bar.Y, Math.Max(bar.Height, bw), bar.Height), bar.Height / 2, fill, false);
        Ui.DrawStats(g, stats, new Rectangle(batteryBox.X, batteryBox.Y + Ui.S(52), batteryBox.Width, Ui.S(48)), temps, false);
        if (chips.Length > 0)
        {
            int x = batteryBox.X + Ui.S(14), cy = batteryBox.Y + Ui.S(104);
            foreach (string c in chips)
            {
                int cw = TextRenderer.MeasureText(g, c, Ui.TileSub, Size.Empty, TextFormatFlags.NoPadding).Width + Ui.S(18);
                if (x + cw > batteryBox.Right - Ui.S(14)) break;
                var box = new Rectangle(x, cy, cw, Ui.S(22));
                Ui.FillRound(g, box, box.Height / 2, Ui.CardOn, false);
                Ui.DrawText(g, c, Ui.TileSub, Ui.Text, box, TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter);
                x += cw + Ui.S(6);
            }
        }
        if (footer != null)
            Ui.DrawText(g, footer, Ui.Footer, Ui.Muted, new Rectangle(pad, h - Ui.S(34), w - 2 * pad, Ui.S(22)), TextFormatFlags.VerticalCenter | TextFormatFlags.HorizontalCenter);
    }
}

class DarkColors : ProfessionalColorTable
{
    public override Color ToolStripDropDownBackground { get { return Ui.Bg; } }
    public override Color MenuBorder { get { return Ui.Border; } }
    public override Color SeparatorDark { get { return Ui.Border; } }
    public override Color SeparatorLight { get { return Ui.Bg; } }
    public override Color ImageMarginGradientBegin { get { return Ui.Bg; } }
    public override Color ImageMarginGradientMiddle { get { return Ui.Bg; } }
    public override Color ImageMarginGradientEnd { get { return Ui.Bg; } }
}

class DarkRenderer : ToolStripProfessionalRenderer
{
    public DarkRenderer() : base(new DarkColors()) { RoundedEdges = false; }

    protected override void OnRenderMenuItemBackground(ToolStripItemRenderEventArgs e)
    {
        if (!e.Item.Enabled || !e.Item.Selected) return;
        var r = new Rectangle(Ui.S(3), 0, e.Item.Width - Ui.S(6), e.Item.Height);
        using (var b = new SolidBrush(Ui.RowHover)) e.Graphics.FillRectangle(b, r);
        using (var b = new SolidBrush(Ui.Accent)) e.Graphics.FillRectangle(b, r.Left, r.Top, Ui.S(3), r.Height);
    }

    protected override void OnRenderItemText(ToolStripItemTextRenderEventArgs e)
    {
        Color c = e.Item.Enabled || "header".Equals(e.Item.Tag) ? Ui.Text : Ui.Muted;
        TextRenderer.DrawText(e.Graphics, e.Text, e.TextFont, e.TextRectangle, c, e.TextFormat);
    }
}

// Notification-area icon showing the active mode; left-click opens the control panel, right-click a short menu
class Tray : IDisposable
{
    readonly NotifyIcon icon = new NotifyIcon();
    readonly ContextMenuStrip menu = new ContextMenuStrip();
    string iconKey;
    int lastTemp = -1;
    public Action OpenPanel, OpenSettings, Quit;

    public Tray(bool visible)
    {
        menu.Renderer = new DarkRenderer();
        menu.ShowImageMargin = false;
        menu.BackColor = Ui.Bg;
        menu.Font = Ui.Menu;
        menu.Opening += (s, e) => { Build(); e.Cancel = false; };
        icon.ContextMenuStrip = menu;
        icon.MouseClick += (s, e) => { if (e.Button == MouseButtons.Left && OpenPanel != null) OpenPanel(); };
        Update(-1);
        icon.Visible = visible;
    }

    static bool LightTaskbar()
    {
        object v = Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme", 0);
        return v is int && (int)v == 1;
    }

    // Mode glyph in the mode's colour; a white dot while the charge limit is held at 100%, amber while staying awake
    public static Bitmap DrawIcon(int size, string glyph, bool light, Color dot, Color colour)
    {
        var bmp = new Bitmap(size, size);
        using (Graphics g = Graphics.FromImage(bmp))
        using (var font = new Font(Ui.IconFamily, size * 0.78f, GraphicsUnit.Pixel))
        using (var brush = new SolidBrush(colour))
        using (var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center })
        {
            g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.DrawString(glyph, font, brush, new RectangleF(0, 0, size, size), sf);
            if (!dot.IsEmpty)
            {
                float d = size * 0.38f;
                using (var ring = new SolidBrush(light ? Color.White : Color.Black)) g.FillEllipse(ring, size - d - 1, size - d - 1, d + 1, d + 1);
                using (var fill = new SolidBrush(dot)) g.FillEllipse(fill, size - d, size - d, d - 1, d - 1);
            }
        }
        return bmp;
    }

    public void Update(int temp)
    {
        if (temp > 0) lastTemp = temp;
        string name = GHelper.ModeName(GHelper.ActiveMode());
        string glyph = GHelper.ModeGlyph(name);
        Ui.SetAccent(Ui.ModeColor(name)); // the whole app follows the mode's colour
        WindowsAccent.Follow(Ui.Accent);  // and so does Windows' accent (if that's switched on)
        bool light = LightTaskbar();
        Color dot = Power.Held ? Color.White : Downloads.On ? Ui.Amber : Color.Empty;
        string key = glyph + dot + light + Ui.Accent.ToArgb();
        if (key != iconKey)
        {
            iconKey = key;
            using (Bitmap bmp = DrawIcon(SystemInformation.SmallIconSize.Width, glyph, light, dot, Ui.Accent))
            {
                IntPtr h = bmp.GetHicon();
                Icon old = icon.Icon;
                icon.Icon = (Icon)Icon.FromHandle(h).Clone();
                Native.DestroyIcon(h);
                if (old != null) old.Dispose();
            }
        }
        string tip = ModePicker.FriendlyModeName() + " · " + Native.Percent() + "%" + (lastTemp > 0 ? " · CPU " + lastTemp + "°C" : "") +
            (Power.TripActive ? " · trip charge" : Power.CalibStep > 0 ? " · calibrating" : "") +
            (Downloads.On ? " · staying awake" : "");
        icon.Text = tip.Length > 63 ? tip.Substring(0, 63) : tip;
    }

    void Build()
    {
        var old = new List<ToolStripItem>();
        foreach (ToolStripItem i in menu.Items) old.Add(i);
        menu.Items.Clear();
        foreach (ToolStripItem i in old) i.Dispose();

        var header = Add(ModePicker.FriendlyModeName() + " · " + Native.Percent() + "%", null);
        header.Font = Ui.MenuBold;
        header.Tag = "header";
        Add("Open control panel", OpenPanel);
        Add("Settings", OpenSettings);
        Separator();
        Add("Quit mode picker", Quit);
    }

    ToolStripMenuItem Add(string text, Action action)
    {
        var item = new ToolStripMenuItem(text) { Padding = new Padding(Ui.S(6), Ui.S(5), Ui.S(10), Ui.S(5)) };
        if (action == null) item.Enabled = false;
        else item.Click += (s, e) => action();
        menu.Items.Add(item);
        return item;
    }

    void Separator() { menu.Items.Add(new ToolStripSeparator()); }

    public Bitmap SnapshotMenu()
    {
        menu.Opacity = 0.01;
        menu.Show(new Point(0, 0));
        var bmp = new Bitmap(menu.Width, menu.Height);
        menu.DrawToBitmap(bmp, new Rectangle(Point.Empty, menu.Size));
        menu.Close();
        return bmp;
    }

    public void Dispose()
    {
        icon.Visible = false;
        icon.Dispose();
        menu.Dispose();
    }
}

class PowerWatcher : NativeWindow
{
    static Guid AcDcPowerSource = new Guid("5d3e9a59-e9d5-4b00-a6bd-ff34ff516548");
    static Guid BatteryPercentage = new Guid("a7ad8041-b45a-4cae-87a3-eecbb468a9e1");
    static Guid DisplayState = new Guid("6fe69556-704a-47a0-8f24-c28d936fda47");
    int lastSource, lastPercent;
    public event Action<bool> SourceChanged;      // true = plugged in
    public event Action<int, int> PercentChanged; // (old %, new %)
    public event Action Resumed;                  // back from sleep
    public event Action<bool> DisplayChanged;     // screen on / off
    public event Action<int> Hotkey;              // one of the Key* ids below

    public const int KeyNote = 1, KeyPin = 2, KeyForceClose = 3, KeySearch = 4;

    [DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr hwnd, int id, uint modifiers, uint key);

    public PowerWatcher()
    {
        lastSource = Native.OnAc() ? 0 : 1;
        lastPercent = Native.Percent();
        CreateHandle(new CreateParams());
        Native.RegisterPowerSettingNotification(Handle, ref AcDcPowerSource, 0);
        Native.RegisterPowerSettingNotification(Handle, ref BatteryPercentage, 0);
        Native.RegisterPowerSettingNotification(Handle, ref DisplayState, 0);
        // Ctrl+Alt+<key>, no auto-repeat
        Register(KeyNote, 0x4E, "Ctrl+Alt+N (quick note)");
        Register(KeyPin, 0x54, "Ctrl+Alt+T (pin on top)");
        Register(KeyForceClose, 0x73, "Ctrl+Alt+F4 (force close)");
        Register(KeySearch, 0x53, "Ctrl+Alt+S (search selection)");
    }

    void Register(int id, uint key, string name)
    {
        if (!RegisterHotKey(Handle, id, 0x2 | 0x1 | 0x4000, key)) Log.Write(name + " is already taken by another app");
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x312 && Hotkey != null) Hotkey((int)m.WParam); // WM_HOTKEY
        // WM_POWERBROADCAST / PBT_POWERSETTINGCHANGE: GUID, data length, then a DWORD of data
        if (m.Msg == 0x218 && (long)m.WParam == 0x8013)
        {
            var setting = (Guid)Marshal.PtrToStructure(m.LParam, typeof(Guid));
            int value = Marshal.ReadInt32(m.LParam, 20);
            if (setting == AcDcPowerSource)
            {
                int source = value == 0 ? 0 : 1; // 0 = AC, 1 = battery, 2 = UPS
                if (source != lastSource)
                {
                    lastSource = source;
                    if (SourceChanged != null) SourceChanged(source == 0);
                }
            }
            else if (setting == BatteryPercentage && value != lastPercent)
            {
                int old = lastPercent;
                lastPercent = value;
                if (PercentChanged != null) PercentChanged(old, value);
            }
            else if (setting == DisplayState && DisplayChanged != null) DisplayChanged(value != 0); // 0 off, 1 on, 2 dimmed
        }
        // PBT_APMRESUMEAUTOMATIC
        else if (m.Msg == 0x218 && (long)m.WParam == 0x12 && Resumed != null) Resumed();
        base.WndProc(ref m);
    }
}

static class ModePicker
{
    const string Dot = " · ";
    const double SilentWatts = 10, GamingWatts = 60, MaxBatteryWatts = 7.5; // starting guesses until it learns

    static readonly List<PickerForm> popups = new List<PickerForm>(); // on screen, oldest first
    static PickerForm open { get { return popups.Count > 0 ? popups[popups.Count - 1] : null; } } // the newest
    static Tray tray;
    static bool pluggedIn, warned20, warned10, warnedWeak, limitRestored;
    static string[] pendingStats;
    static int pulses, hotCount, lastTemp = -1;
    static bool hotArmed = true, sampling;
    static DateTime hotQuietUntil;
    static int memCount;
    static bool memArmed = true;
    static DateTime memQuietUntil;
    static DateTime lastPulseAt, activeSince = DateTime.UtcNow, breakSnoozedUntil, displayOffAt;
    static int lastPulsePct;
    static bool lastPulseAc;
    static TimeSpan hotWakeGap; // woke up hot; confirm on the next tick

    static void After(int ms, Action action)
    {
        var t = new System.Windows.Forms.Timer { Interval = ms };
        t.Tick += (s, e) => { t.Stop(); t.Dispose(); action(); };
        t.Start();
    }

    // ---- Popups ----

    // Popups stack up from the corner, newest at the bottom, at most 3. A popup in the same Group replaces the
    // older one (e.g. "Cleaning up…" then "1.4 GB freed").
    static void Show(PickerForm f)
    {
        foreach (PickerForm p in new List<PickerForm>(popups))
            if (f.Group != null && p.Group == f.Group) Dismiss(p);
        while (popups.Count >= 3) Dismiss(popups[0]);
        Native.EcoQoS(false);
        popups.Add(f);
        f.FormClosed += (s, e) =>
        {
            popups.Remove(f);
            Restack();
            if (popups.Count == 0 && panel == null) { Native.EcoQoS(true); Native.TrimMemory(); }
        };
        Restack();
        f.Present();
    }

    static void Dismiss(PickerForm p)
    {
        popups.Remove(p);
        p.Pick(null);
    }

    static void DismissAll()
    {
        foreach (PickerForm p in new List<PickerForm>(popups)) Dismiss(p);
    }

    // Newest in the corner, older ones above it
    static void Restack()
    {
        int y = Screen.PrimaryScreen.WorkingArea.Bottom - Ui.S(16);
        for (int i = popups.Count - 1; i >= 0; i--)
        {
            PickerForm p = popups[i];
            y -= p.Height;
            if (p.Visible) p.MoveTo(y); else p.Top = y;
            y -= Ui.S(10);
        }
    }

    static readonly List<PickerForm> deferred = new List<PickerForm>(); // non-urgent popups waiting for you to leave a fullscreen game

    // Non-urgent popups wait until no game or video is fullscreen (checked every 30 s)
    static void Defer(PickerForm f)
    {
        if (!Native.FullscreenApp() && !Busy()) { Show(f); return; }
        deferred.Add(f);
    }

    static PickerForm Info(string overline, string heading, params Choice[] choices)
    {
        return new PickerForm(overline, heading, choices, null) { IdleText = "Closing", TimeoutMs = 30000 };
    }

    static Choice Ok(string desc) { return new Choice("", "Got it", desc, false, () => { }); }

    static Choice UsbC()
    {
        return new Choice("", "Low-power charging", "Silent" + Dot + "Eco GPU" + Dot + "60 Hz" + Dot + "fits a 45 W USB-C charger", false,
            () => { GHelper.ModeAndGpu(2, GHelper.GpuEco); GHelper.Set60Hz(); });
    }

    // The same choice as the chip on the plug popup and in the panel (already plugged in, so it asks about the charger)
    static Choice UsbCOnPower()
    {
        Choice usb = UsbC();
        usb.Desc = "On USB-C power? Silent" + Dot + "Eco GPU" + Dot + "60 Hz";
        return usb;
    }

    // Closes the panel first, so the action's popup has the corner to itself
    static void CloseThen(Action action)
    {
        if (panel != null) panel.Close();
        action();
    }

    [StructLayout(LayoutKind.Sequential)]
    struct GamingEventAttributes { public int Length; public IntPtr Descriptor; public int Inherit; }

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool ConvertStringSecurityDescriptorToSecurityDescriptor(string sddl, uint revision, out IntPtr descriptor, IntPtr size);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern Microsoft.Win32.SafeHandles.SafeWaitHandle CreateEvent(ref GamingEventAttributes attributes, bool manualReset, bool initialState, string name);

    [DllImport("kernel32.dll")]
    static extern IntPtr LocalFree(IntPtr h);

    // Apply the medium-integrity label at creation so the signed-in user's standard Glass process can signal.
    static EventWaitHandle GamingEvent(string name)
    {
        string me;
        using (var user = System.Security.Principal.WindowsIdentity.GetCurrent()) me = user.User.Value;
        IntPtr descriptor;
        string sddl = "D:(A;;0x100002;;;" + me + ")(A;;GA;;;SY)S:(ML;;NW;;;ME)";
        if (!ConvertStringSecurityDescriptorToSecurityDescriptor(sddl, 1, out descriptor, IntPtr.Zero))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        try
        {
            var attributes = new GamingEventAttributes { Length = Marshal.SizeOf(typeof(GamingEventAttributes)), Descriptor = descriptor };
            var handle = CreateEvent(ref attributes, false, false, name);
            int error = Marshal.GetLastWin32Error();
            if (handle.IsInvalid || error == 183)
            {
                handle.Dispose();
                throw new System.ComponentModel.Win32Exception(error);
            }
            var signal = new EventWaitHandle(false, EventResetMode.AutoReset);
            var temporary = signal.SafeWaitHandle;
            signal.SafeWaitHandle = handle;
            temporary.Dispose();
            return signal;
        }
        finally { LocalFree(descriptor); }
    }

    // The two choices for this power source, with ACTIVE on the mode G-Helper really has on
    static Choice[] ModeChoices(bool ac)
    {
        int active = GHelper.ActiveMode();
        var list = new List<Choice>();
        if (ac)
        {
            int work = GHelper.FindMode("Plugged In");
            if (GHelper.ModeKey(work) != 0)
                list.Add(new Choice("\uE821", "Work", "Cool and quiet" + Dot + "apps, browsing and calls", active == work,
                    () => GHelper.Hotkeys(GHelper.ModeKey(work))));
            list.Add(new Choice("\uE7FC", "Gaming", "Balanced at full power" + Dot + "RTX 4070 ready", active == 0,
                () => GHelper.ModeAndGpu(0, GHelper.GpuStandard)));
        }
        else
        {
            double mwh = Native.Battery().RemainingCapacity;
            // Eco too: after "Gaming on battery" the RTX 4070 would otherwise stay on and drain the battery
            var silent = new Choice("\uE708", "Silent", "Quiet fans" + Dot + "RTX off" + Dot + "browsing, video", active == 2,
                () => GHelper.ModeAndGpu(2, GHelper.GpuEco));
            var gaming = new Choice("\uE7FC", "Gaming on battery", "Balanced + RTX 4070 on" + Dot + "drains fast", active == 0,
                () => GHelper.ModeAndGpu(0, GHelper.GpuStandard));
            silent.Estimate = BatteryStats.TimeLeft(mwh, 2, SilentWatts);
            gaming.Estimate = BatteryStats.TimeLeft(mwh, 0, GamingWatts);
            list.Add(silent);
            list.Add(gaming);
        }
        return list.ToArray();
    }

    // Footer when neither choice is the active mode: "Keeping Turbo in 12s"
    static string KeepingText() { return "Keeping " + FriendlyModeName(); }

    static PickerForm Unplugged(string heading)
    {
        return new PickerForm("ON BATTERY" + Dot + Native.Percent() + "%", heading, ModeChoices(false), null) { IdleText = KeepingText() };
    }

    static PickerForm PluggedIn(string heading, string[] stats, bool limitBack)
    {
        Choice usb = UsbCOnPower();
        string overline = "PLUGGED IN" + (limitBack ? Dot + "CHARGE LIMIT BACK TO " + Power.SavedLimit() + "%" : "");
        return new PickerForm(overline, heading, ModeChoices(true), usb, null, stats) { IdleText = KeepingText() };
    }

    static PickerForm LowBattery(int percent, double remainingMwh)
    {
        int active = GHelper.ActiveMode();
        int maxBattery = GHelper.FindMode("Max Battery");
        var choices = new List<Choice>();
        if (GHelper.ModeKey(maxBattery) != 0)
        {
            var max = new Choice("", "Max Battery", "Stretch what's left" + Dot + "fans off", active == maxBattery,
                () => GHelper.ModeAndGpu(maxBattery, GHelper.GpuEco));
            max.Estimate = BatteryStats.TimeLeft(remainingMwh, maxBattery, MaxBatteryWatts);
            choices.Add(max);
        }
        var silent = new Choice("", "Silent", "Quiet and efficient" + Dot + "smooth browsing", active == 2,
            () => GHelper.ModeAndGpu(2, GHelper.GpuEco));
        silent.Estimate = BatteryStats.TimeLeft(remainingMwh, 2, SilentWatts);
        choices.Add(silent);
        return new PickerForm("BATTERY LOW" + Dot + percent + "%", "Time to save power", choices.ToArray(), null, Ui.Amber, null) { Group = "battery" };
    }

    static PickerForm WeakCharger(int percent)
    {
        return new PickerForm("PLUGGED IN" + Dot + "BATTERY DRAINING" + Dot + percent + "%", "Charger can't keep up", new[] { UsbC() }, null, Ui.Amber, null) { Group = "battery" };
    }

    static PickerForm Hot(int temp, Hog hog)
    {
        var choices = new List<Choice>();
        if (hog != null && hog.Closable)
        {
            string name = hog.Name;
            choices.Add(new Choice("", "Close " + hog.Label, "Using " + Math.Round(hog.Cpu) + "% of the CPU" + Dot + "you can save first", false,
                () => Hogs.Close(name)));
        }
        else if (hog != null && hog.Background)
            choices.Add(new Choice("", hog.Label, "Background app at " + Math.Round(hog.Cpu) + "% CPU" + Dot + "close it from its tray icon", false, () => { }));
        else if (hog != null)
            choices.Add(new Choice("", hog.Label, "Windows task at " + Math.Round(hog.Cpu) + "% CPU" + Dot + "usually stops soon", false, () => { }));
        else
            choices.Add(new Choice("", "Check the airflow", "Nothing's busy" + Dot + "hard, flat surface, vents clear", false, () => { }));
        if (GHelper.ActiveMode() != 2)
            choices.Add(new Choice("", "Switch to Silent", "Cools it down fast" + Dot + "quieter, a bit slower", false,
                () => GHelper.Hotkeys(GHelper.ModeKey(2))));
        var f = new PickerForm("RUNNING HOT" + Dot + temp + "°C", hog != null ? "Something's heating it up" : "Hot, but nothing's busy",
            choices.ToArray(), null) { IdleText = "Closing", TimeoutMs = 20000 };
        return f;
    }

    static string Gb(double bytes) { return (bytes / 1073741824.0).ToString("0.0", CultureInfo.InvariantCulture) + " GB"; }

    static PickerForm LowMemory(int load, List<Hog> hogs)
    {
        var choices = new List<Choice>();
        foreach (Hog h in hogs)
        {
            string name = h.Name;
            choices.Add(new Choice("", "Close " + h.Label, "Using " + Gb(h.Bytes) + Dot + "you can save first", false, () => Hogs.Close(name)));
        }
        if (choices.Count == 0)
            choices.Add(new Choice("", "Restart when you can", "Nothing big to close" + Dot + "a restart frees it all", false, () => { }));
        return new PickerForm("MEMORY ALMOST FULL" + Dot + load + "%", "Running low on memory", choices.ToArray(), null, Ui.Amber, null)
            { IdleText = "Closing", TimeoutMs = 20000 };
    }

    static PickerForm GpuAwake(Hog hog)
    {
        string name = hog.Name, path = hog.Path;
        return new PickerForm("RTX 4070 KEPT AWAKE BY", hog.Label, new[] {
            new Choice("", "Always use integrated GPU", "Cooler, quieter, less drain" + Dot + "applies when you reopen it", false,
                () => GpuWatch.UseIntegrated(path)),
            new Choice("", "Leave it on the RTX 4070", "Don't ask about this app again", false, () => GpuWatch.Ignore(name)) },
            null, Ui.Amber, null) { IdleText = "Closing", TimeoutMs = 20000 };
    }

    // ---- Control panel ----

    static ControlPanel panel;

    static void OpenPanel(string view)
    {
        if (panel != null) { panel.CloseAnimated(); return; }
        if (DateTime.UtcNow - ControlPanel.LastClosed < TimeSpan.FromMilliseconds(400)) return; // the tray click that closed it
        DismissAll();
        Native.EcoQoS(false);
        if (view == "home") { CountSizes(); Snippets.Refresh(); }
        panel = new ControlPanel(PanelContent(), view);
        panel.FormClosed += (s, e) => { panel = null; if (open == null) { Native.EcoQoS(true); Native.TrimMemory(); } };
        panel.ShowAnimated();
    }

    // The same name the mode list uses ("Work", "Gaming on battery"), not G-Helper's internal one
    internal static string FriendlyModeName()
    {
        foreach (Choice c in ModeChoices(Native.OnAc())) if (c.IsCurrent) return c.Title;
        string name = GHelper.ModeName(GHelper.ActiveMode());
        return name == "Plugged In" ? "Work" : name;
    }

    // What's switched on right now, shown as chips under the panel's title
    static string[] StatusChips()
    {
        var chips = new List<string>();
        if (Downloads.On) chips.Add("Staying awake");
        if (Power.TripActive) chips.Add("Trip charge");
        if (Power.CalibStep > 0) chips.Add("Calibrating " + Power.CalibStep + "/3");
        if (pinned.Count > 0) chips.Add(pinned.Count + " pinned");
        if (Snippets.Count > 0) chips.Add("Snippets on");
        foreach (KeyValuePair<string, int> d in Bluetooth.Levels()) chips.Add(d.Key + " " + d.Value + "%");
        return chips.ToArray();
    }

    // CPU temperature over the last 10 minutes (one reading every 10 s at most) for the sparkline
    static readonly List<KeyValuePair<DateTime, int>> temps = new List<KeyValuePair<DateTime, int>>();

    static void RecordTemp(int t)
    {
        if (t <= 0) return;
        DateTime now = DateTime.UtcNow;
        if (temps.Count > 0 && now - temps[temps.Count - 1].Key < TimeSpan.FromSeconds(10)) return;
        temps.Add(new KeyValuePair<DateTime, int>(now, t));
        while (now - temps[0].Key > TimeSpan.FromMinutes(10)) temps.RemoveAt(0);
    }

    static int[] TempHistory()
    {
        var a = new int[temps.Count];
        for (int i = 0; i < a.Length; i++) a[i] = temps[i].Value;
        return a;
    }

    static string TileTip(string title)
    {
        switch (title)
        {
            case "Stay awake": return "Keeps the laptop awake until downloads finish, then hibernates";
            case "Full charge": return "Charges to 100% once for a trip; back to your limit after";
            case "Optimize": return "Deletes temp files older than 3 days and game clips older than " + Optimizer.ClipDays + " days";
            case "Shaders": return "Clears GPU shader caches; fixes stutter after driver updates";
            case "Calibrate": return "Recalibrates the battery gauge over about a day";
            case "Game clips": return "Opens NVIDIA's Fortnite highlights; each is deleted after " + Optimizer.ClipDays + " days";
            case "Notes": return "Opens your quick notes; Ctrl+Alt+N adds one from anywhere";
            case "Snippets": return "Your text snippets: type ;code then Space to expand";
            case "Wi-Fi fix": return "Resets the Wi-Fi adapter and DNS, then checks you're online";
            default: return null;
        }
    }

    static PanelModel PanelContent()
    {
        return new PanelModel
        {
            Overline = PanelOverline,
            Heading = FriendlyModeName,
            Stats = PanelStats,
            TempHistory = TempHistory,
            Chips = StatusChips,
            Battery = Native.Percent,
            Charging = () => Native.Battery().Charging != 0,
            Modes = PanelModes,
            Chip = () => Native.OnAc() ? UsbCOnPower() : null,
            Tiles = PanelTiles,
            Footer = PanelFooter,
            Alerts = AlertSwitches,
            Tweaks = SystemSwitches,
            Master = () => new VolumeLine { Name = "Sound", Get = () => Audio.Master, Set = v => Audio.Master = v },
            Sound = SoundLines,
            OutputName = Audio.OutputName,
            SoundClosed = () => Audio.Release(soundApps),
            OpenMixer = () => Bg.Open("ms-settings:apps-volume"),
            FixSound = FixAudio,
            CloseThen = CloseThen
        };
    }

    // ---- Volume mixer (the speaker button in the panel) ----

    static List<AppVolume> soundApps;

    static VolumeLine[] SoundLines()
    {
        Audio.Release(soundApps);
        soundApps = Audio.Apps();
        var lines = new List<VolumeLine> { new VolumeLine { Name = "All sound", Get = () => Audio.Master, Set = v => Audio.Master = v } };
        foreach (AppVolume app in soundApps)
        {
            AppVolume a = app;
            lines.Add(new VolumeLine { Name = a.Name, Get = () => a.Level, Set = v => a.Level = v });
        }
        return lines.ToArray();
    }

    // ---- Pin a window on top (Ctrl+Alt+T) ----

    static readonly Dictionary<IntPtr, PinBorder> pinned = new Dictionary<IntPtr, PinBorder>();
    static System.Windows.Forms.Timer pinWatch;

    // The window in front stays above everything (with a thin red frame); press again to unpin
    static void TogglePin()
    {
        IntPtr h = Native.GetForegroundWindow();
        if (!WindowTools.AppWindow(h)) return;
        PinBorder border;
        if (pinned.TryGetValue(h, out border)) Unpin(h);
        else
        {
            WindowTools.SetOnTop(h, true);
            border = new PinBorder();
            pinned[h] = border;
            border.Follow(h);
        }
        if (pinned.Count > 0 && pinWatch == null)
        {
            pinWatch = new System.Windows.Forms.Timer { Interval = 250 }; // keeps the frame on the window while it moves
            pinWatch.Tick += (s, e) =>
            {
                foreach (IntPtr w in new List<IntPtr>(pinned.Keys))
                {
                    if (WindowTools.IsWindow(w)) pinned[w].Follow(w);
                    else { pinned[w].Close(); pinned.Remove(w); } // the app was closed
                }
                StopPinWatchIfDone();
            };
            pinWatch.Start();
        }
        StopPinWatchIfDone();
    }

    static void Unpin(IntPtr h)
    {
        PinBorder border;
        if (!pinned.TryGetValue(h, out border)) return;
        if (WindowTools.IsWindow(h)) WindowTools.SetOnTop(h, false);
        border.Close();
        pinned.Remove(h);
    }

    static void StopPinWatchIfDone()
    {
        if (pinned.Count > 0 || pinWatch == null) return;
        pinWatch.Stop();
        pinWatch.Dispose();
        pinWatch = null;
    }

    // ---- Force-close a frozen app (Ctrl+Alt+F4) ----

    static void ForceClose()
    {
        IntPtr h = Native.GetForegroundWindow();
        if (!WindowTools.AppWindow(h)) return;
        int pid;
        Native.GetWindowThreadProcessId(h, out pid);
        string name;
        Process target; // held open from now on: its number can't go to another program before "Force close anyway" is clicked
        try { target = Process.GetProcessById(pid); name = target.ProcessName; IntPtr held = target.Handle; } catch { return; }
        if (Hogs.IsProtected(name)) { target.Dispose(); Show(Info("FORCE CLOSE", "Can't close that one", Ok("It's part of Windows"))); return; }
        string label = Hogs.Describe(name).Label;
        Action kill = () =>
        {
            try { if (!target.HasExited) target.Kill(); } // (closed by itself meanwhile: nothing to do)
            catch (Exception e) { Log.Write(e); }
            target.Dispose();
        };
        if (WindowTools.Frozen(h))
        {
            kill();
            Show(Info("FORCE CLOSE", label + " closed", Ok("It had stopped responding")));
        }
        else
        {
            PickerForm ask = Info("FORCE CLOSE", label + " is responding",
                new Choice("", "Force close anyway", "Anything unsaved in it is lost", false, kill),
                new Choice("", "Leave it open", "Nothing changes", false, () => { }));
            ask.FormClosed += (s, e) => target.Dispose(); // also when it times out or is closed with X
            Show(ask);
        }
    }

    // ---- Search the selected text (Ctrl+Alt+S) ----

    static void SearchSelection()
    {
        // In a terminal Ctrl+C would stop whatever is running, so there it searches what you last copied
        var cls = new StringBuilder(64);
        Native.GetClassName(Native.GetForegroundWindow(), cls, cls.Capacity);
        if (cls.ToString() == "ConsoleWindowClass" || cls.ToString() == "CASCADIA_HOSTING_WINDOW_CLASS")
        {
            string copied = null;
            try { if (Clipboard.ContainsText()) copied = Clipboard.GetText().Trim(); } catch { }
            if (string.IsNullOrEmpty(copied)) Show(Info("SEARCH", "Copy it first", Ok("In a terminal: copy the text, then press Ctrl+Alt+S")));
            else Bg.Open("https://www.google.com/search?q=" + Uri.EscapeDataString(copied.Length > 300 ? copied.Substring(0, 300) : copied));
            return;
        }
        WhenKeysReleased(20, () =>
        {
            DataObject saved = null;
            try { saved = CopyOf(Clipboard.GetDataObject()); Clipboard.Clear(); } catch { }
            // Copy the selection (Ctrl+C), read it, then put back what was on the clipboard
            Native.keybd_event(0x11, 0, 0, UIntPtr.Zero);
            Native.keybd_event(0x43, 0, 0, UIntPtr.Zero);
            Native.keybd_event(0x43, 0, 2, UIntPtr.Zero);
            Native.keybd_event(0x11, 0, 2, UIntPtr.Zero);
            After(250, () =>
            {
                string text = null;
                try { if (Clipboard.ContainsText()) text = Clipboard.GetText(); } catch { }
                try { if (saved != null) Clipboard.SetDataObject(saved, true); } catch { }
                text = (text ?? "").Trim();
                if (text.Length == 0) { Show(Info("SEARCH", "Nothing selected", Ok("Select some text, then press Ctrl+Alt+S"))); return; }
                if (text.Length > 300) text = text.Substring(0, 300);
                Bg.Open("https://www.google.com/search?q=" + Uri.EscapeDataString(text));
            });
        });
    }

    // Ctrl+Alt+S is still held when the hotkey fires; Ctrl+C has to wait until they're let go
    static void WhenKeysReleased(int tries, Action then)
    {
        if (WindowTools.ModifiersUp() || tries <= 0) then();
        else After(50, () => WhenKeysReleased(tries - 1, then));
    }

    static DataObject CopyOf(IDataObject data)
    {
        if (data == null) return null;
        var copy = new DataObject();
        foreach (string format in data.GetFormats(false))
            try { object v = data.GetData(format, false); if (v != null) copy.SetData(format, v); } catch { }
        return copy;
    }

    // ---- Wi-Fi quick fix ----

    static bool fixingWifi;

    // Clears the DNS cache and restarts the Wi-Fi adapter, then checks for internet (about 20-30 s)
    static void FixWifi()
    {
        if (fixingWifi) return;
        fixingWifi = true;
        PickerForm working = Info("WI-FI FIX", "Resetting Wi-Fi…", Ok("Takes about 20 seconds" + Dot + "you'll be offline briefly"));
        working.Group = "wifi";
        Show(working);
        Bg.Run(() =>
        {
            Match m = Regex.Match(Bg.Tool("netsh.exe", "wlan show interfaces", 5000) ?? "", "^\\s*Name\\s*:\\s*(.+?)\\s*$", RegexOptions.Multiline);
            Bg.Tool("ipconfig.exe", "/flushdns", 10000);
            if (m.Success)
            {
                string adapter = m.Groups[1].Value.Replace("\"", "");
                Bg.Tool("netsh.exe", "interface set interface name=\"" + adapter + "\" admin=disabled", 10000);
                Thread.Sleep(2000);
                Bg.Tool("netsh.exe", "interface set interface name=\"" + adapter + "\" admin=enabled", 10000);
            }
            string ssid = null;
            bool online = false;
            for (int i = 0; i < 15 && !online; i++)
            {
                Thread.Sleep(2000);
                ssid = WifiName();
                online = (ssid != null || wifiNeedsLocation) && Online(); // (name hidden: connected all the same)
            }
            Bg.Post(() =>
            {
                fixingWifi = false;
                PickerForm result = online ? Info("WI-FI FIX", "Back online", Ok(ssid != null ? "Connected to " + ssid : "Connected"))
                    : Info("WI-FI FIX", "Still no internet", Ok(ssid != null ? "Wi-Fi is connected" + Dot + "the router or provider may be down"
                                                                              : "Not connected" + Dot + "pick a network in Windows' Wi-Fi menu"));
                result.Group = "wifi"; // replaces "Resetting Wi-Fi…"
                Show(result);
            });
        }, () => fixingWifi = false);
    }

    // ---- Audio fix (Volume page) ----

    static bool fixingAudio;

    // Restarts Windows' audio (about 10 s): for crackling, distorted sound or a red X on the speaker icon
    static void FixAudio()
    {
        if (fixingAudio) return;
        fixingAudio = true;
        PickerForm working = Info("AUDIO FIX", "Restarting audio…", Ok("Takes about 10 seconds" + Dot + "sound stops briefly"));
        working.Group = "audio";
        Show(working);
        Bg.Run(() =>
        {
            string output = null;
            try { output = Audio.Fix(); }
            finally
            {
                Bg.Post(() =>
                {
                    fixingAudio = false;
                    Audio.Watch();
                    PickerForm result = output != null ? Info("AUDIO FIX", "Sound is back", Ok("Playing through " + output))
                        : Info("AUDIO FIX", "Still no sound device", Ok("Restart the laptop" + Dot + "if it keeps happening, reinstall the Realtek driver"));
                    result.Group = "audio"; // replaces "Restarting audio…"
                    Show(result);
                });
            }
        });
    }

    static bool Online()
    {
        try
        {
            // Windows' own connectivity check over HTTP (works where ping is blocked; a captive portal returns its own page)
            var req = (System.Net.HttpWebRequest)System.Net.WebRequest.Create("http://www.msftconnecttest.com/connecttest.txt");
            req.Timeout = req.ReadWriteTimeout = 3000;
            using (var res = req.GetResponse())
            using (var reader = new StreamReader(res.GetResponseStream()))
                return reader.ReadToEnd().Trim() == "Microsoft Connect Test";
        }
        catch { return false; }
    }

    // ---- Text snippets ----

    static string SnippetsStatus()
    {
        int n = Snippets.Count;
        return n == 0 ? "Add yours" : n + " saved";
    }

    static void OpenSnippets()
    {
        try { Snippets.CreateFileIfMissing(); } catch (Exception e) { Log.Write(e); }
        Bg.Open(Snippets.FilePath);
    }

    static string PanelOverline()
    {
        int h = Power.Health();
        return (Native.OnAc() ? "Plugged in" : "On battery") + Dot + Native.Percent() + "%" + (h > 0 ? Dot + "Health " + h + "%" : "");
    }

    static string[] PanelStats()
    {
        int temp = Atk.CpuTemp(), ram = Native.MemoryLoad(), gpu = GHelper.ConfigInt("gpu_mode", -1);
        RecordTemp(temp);
        Native.BatteryState b = Native.Battery();
        string power, powerLabel;
        if (b.AcOnLine == 0)
        {
            int mode = GHelper.ActiveMode();
            power = BatteryStats.TimeLeft(b.RemainingCapacity, mode, mode == 2 ? SilentWatts : mode == 0 ? GamingWatts : 12) ?? "—";
            powerLabel = "BATTERY LEFT";
        }
        else
        {
            int limit = Power.Held ? 100 : Power.SavedLimit();
            // "At limit" rather than "Full": it's holding at the charge limit, not at 100%
            power = b.Charging != 0 ? "Charging" : Native.Percent() >= limit - 1 ? (limit >= 100 ? "Full" : "At limit") : "Plugged";
            powerLabel = "LIMIT " + limit + "%";
        }
        return new[] {
            temp > 0 ? temp + "°C" : "—", "CPU",
            ram >= 0 ? ram + "%" : "—", "MEMORY",
            gpu == 0 ? "Eco" : gpu == 1 ? "Standard" : gpu == 2 ? "Ultimate" : "—", "GPU MODE",
            power, powerLabel };
    }

    // Same two choices as the plug/unplug popup, marked by the mode that's really active
    static Choice[] PanelModes() { return ModeChoices(Native.OnAc()); }

    // Folder sizes for the tiles, counted in the background and reused for 10 minutes (-1 = not counted yet)
    static double shaderBytes = -1, clipBytes = -1;
    static DateTime sizesAt;
    static bool counting;

    static void CountSizes()
    {
        if (counting || DateTime.UtcNow - sizesAt < TimeSpan.FromMinutes(10)) return;
        counting = true;
        Bg.Run(() =>
        {
            double shaders = Shaders.Bytes();
            string clips = Optimizer.ClipsFolder();
            double clipsSize = Directory.Exists(clips) ? Optimizer.FolderBytes(clips) : 0;
            Bg.Post(() =>
            {
                shaderBytes = shaders;
                clipBytes = clipsSize;
                sizesAt = DateTime.UtcNow;
                counting = false;
                if (panel != null) panel.RefreshTiles();
            });
        }, () => counting = false);
    }

    static Tile[] PanelTiles()
    {
        int health = Power.Health();
        return new[] {
            MakeTile("", "Stay awake",
                () => Downloads.On ? Downloads.NetMBps.ToString("0.0", CultureInfo.InvariantCulture) + " MB/s" : "Off",
                () => Downloads.On, () => { if (Downloads.On) StopAwake(); else StartAwake(); }),
            MakeTile("", "Full charge",
                () => Power.CalibStep > 0 ? "Calibrating" : Power.TripActive ? "On · 100%" : "For a trip",
                () => Power.TripActive, () => { if (Power.CalibStep > 0) Show(CalibPopup()); else if (Power.TripActive) StopTrip(); else StartTrip(); }),
            MakeTile("", "Optimize", () => "Temp files", () => false, RunOptimize),
            MakeTile("", "Shaders", () => shaderBytes < 0 ? "Counting…" : Gb(shaderBytes), () => false, () => Show(ShaderOffer(null))),
            MakeTile("", "Calibrate",
                () => Power.CalibStep > 0 ? "Step " + Power.CalibStep + " of 3" : health > 0 ? "Health " + health + "%" : "Battery gauge",
                () => Power.CalibStep > 0, () => Show(Power.CalibStep == 0 ? CalibConfirm() : CalibPopup())),
            MakeTile("", "Game clips", () => clipBytes < 0 ? "Counting…" : clipBytes > 0 ? Gb(clipBytes) : "None yet", () => false, OpenClips),
            MakeTile("", "Notes", NotesStatus, () => false, OpenNotes),
            MakeTile("", "Snippets", SnippetsStatus, () => false, OpenSnippets),
            MakeTile("", "Wi-Fi fix", () => "Reset Wi-Fi", () => false, FixWifi) };
    }

    // Tiles close the panel first so their confirmation popup has the corner to itself
    static Tile MakeTile(string glyph, string title, Func<string> status, Func<bool> active, Action run)
    {
        return new Tile(glyph, title, status, active, () => CloseThen(run)) { Tooltip = TileTip(title) };
    }

    static string PanelFooter()
    {
        string last = State.Get("last_session");
        return last != null ? "Last on battery: " + last : "Esc to close" + Dot + "1 / 2 to pick a mode";
    }

    static ToggleSpec Alert(string key, string title, string desc)
    {
        return new ToggleSpec(title, desc, () => Feature.On(key), on => Feature.Set(key, on));
    }

    static ToggleSpec[] AlertSwitches()
    {
        string home = State.Get("home_wifi");
        return new[] {
            Alert("plug", "Plug / unplug popup", "Pick a mode when the charger changes"),
            Alert("battery", "Battery warnings", "Low battery, weak charger"),
            Alert("heat", "High temperature", "Names the app heating it up"),
            Alert("memory", "Low memory", "At 90% RAM, names the biggest apps"),
            Alert("gpu", "RTX 4070 watcher", "Apps keeping the big GPU awake"),
            Alert("sleep", "Sleep check", "Fast drain or heat while asleep"),
            Alert("break", "Break reminder", "After 2 hours on screen"),
            Alert("disk", "Low disk space", "When C: drops under " + DiskLowGb + " GB free"),
            Alert("restart", "Restart reminder", "After " + RestartDays + " days without a restart"),
            Alert("headphones", "Headphones pause", "Pauses when they disconnect"),
            Alert("quiet", "Quiet wake", "Mutes speakers away from " + (string.IsNullOrEmpty(home) ? "home Wi-Fi" : home.Replace(";", ", "))),
            Alert("shaders", "Driver update cleanup", "Offers to clear shader caches"),
            Alert("slash", "Slash lighting", "Lid lights react to charger, downloads, alerts") };
    }

    static ToggleSpec[] SystemSwitches()
    {
        ToggleSpec[] all = new[] {
            new ToggleSpec("Game Bar recording off", "You have NVIDIA clips · saves a few FPS", () => Tweaks.GameBarRecordingOff, v => Tweaks.GameBarRecordingOff = v),
            new ToggleSpec("Windowed game boost", "Lower latency in borderless games", () => Tweaks.WindowedGames, v => Tweaks.WindowedGames = v),
            new ToggleSpec("Mouse acceleration off", "Steadier aim with a mouse", () => Tweaks.MouseAccelOff, v => Tweaks.MouseAccelOff = v),
            new ToggleSpec("Transparency off", "Less GPU work, a bit more battery", () => Tweaks.TransparencyOff, v => Tweaks.TransparencyOff = v),
            new ToggleSpec("Hibernate after 3 h asleep", "On battery · stops drain in a bag", () => Tweaks.HibernateAfterSleep, v => Tweaks.HibernateAfterSleep = v),
            new ToggleSpec("Weekly cleanup", "Old temp files · game clips auto-delete after " + Optimizer.ClipDays + " days", () => Feature.On("cleanup", false), v => Feature.Set("cleanup", v)),
            new ToggleSpec("Auto-hide taskbar", "OLED care · slides up at the bottom edge", () => Tweaks.TaskbarAutoHide, v => Tweaks.TaskbarAutoHide = v),
            new ToggleSpec("Screen off after locking", "OLED care · 1 min after Win+L, never while working", () => Tweaks.ScreenOffAfterLock, v => Tweaks.ScreenOffAfterLock = v),
            new ToggleSpec("Dim paused fullscreen", "OLED care · paused game/video, untouched 10 min", () => Feature.On("dim"), v => Feature.Set("dim", v)),
            new ToggleSpec("Dark mode", "OLED care · dark Windows and apps", () => Tweaks.DarkMode, v => Tweaks.DarkMode = v),
            new ToggleSpec("Glass background", "Frosted panel and popups", () => Feature.On("glass"), v => { Feature.Set("glass", v); Ui.Glass = v; }),
            new ToggleSpec("Windows accent follows mode", "Start and highlights · off puts your old colour back", () => Feature.On("winaccent"),
                v => { Feature.Set("winaccent", v); if (v) WindowsAccent.Follow(Ui.Accent); else WindowsAccent.Restore(); }) };
        // Glass hides the taskbar itself while it runs: the switch would fight it (and count as "still off" after Optimize)
        return GlassRunning() ? Array.FindAll(all, t => t.Title != "Auto-hide taskbar") : all;
    }

    static bool GlassRunning()
    {
        Process[] p = Process.GetProcessesByName("Glass");
        foreach (Process x in p) x.Dispose();
        return p.Length > 0;
    }

    // ---- Quick notes ----

    static NoteForm note;

    static void OpenNoteBox()
    {
        if (note != null) { note.Activate(); return; }
        if (panel != null) panel.Close();
        Native.EcoQoS(false);
        note = new NoteForm();
        note.FormClosed += (s, e) => { note = null; if (open == null && panel == null) { Native.EcoQoS(true); Native.TrimMemory(); } };
        note.ShowAnimated();
    }

    static string NotesStatus() { return "Ctrl+Alt+N"; }

    // The tile opens your notes file (made empty if it doesn't exist yet)
    static void OpenNotes()
    {
        try { if (!File.Exists(NoteForm.FilePath)) File.WriteAllText(NoteForm.FilePath, ""); } catch (Exception e) { Log.Write(e); }
        Bg.Open(NoteForm.FilePath);
    }

    // ---- Dim a paused fullscreen game or video (OLED care) ----

    static Dimmer dimmer;
    static int silentChecks;
    static System.Windows.Forms.Timer dimWatch;
    static DateTime padAt; // last time a game controller was used

    // Every 30 s: fullscreen, no mouse/keyboard/controller for 10 minutes, and silent on 3 checks in a row (so a quiet movie scene doesn't count)
    static void CheckDim()
    {
        if (dimmer != null) return;
        if (Feature.On("dim") && Native.PadUsed()) padAt = DateTime.UtcNow;
        bool paused = Feature.On("dim") && Native.IdleSeconds() >= 600 && DateTime.UtcNow - padAt >= TimeSpan.FromMinutes(10)
            && Native.FullscreenApp() && !Audio.Playing();
        silentChecks = paused ? silentChecks + 1 : 0;
        if (silentChecks < 3) return;
        silentChecks = 0;
        Rectangle screen = Screen.FromHandle(Native.GetForegroundWindow()).Bounds;
        dimmer = new Dimmer(screen);
        dimmer.Show();
        int ticks = 0;
        dimWatch = new System.Windows.Forms.Timer { Interval = 1000 };
        dimWatch.Tick += (s, e) =>
        {
            ticks++;
            // Back to normal the moment you're back: any input, leaving fullscreen, or sound (checked every 3 s)
            if (Native.IdleSeconds() < 2 || Native.PadUsed() || !Native.FullscreenApp() || (ticks % 3 == 0 && Audio.Playing())) Undim();
        };
        dimWatch.Start();
    }

    static void Undim()
    {
        if (dimWatch != null) { dimWatch.Stop(); dimWatch.Dispose(); dimWatch = null; }
        if (dimmer != null) { dimmer.Close(); dimmer = null; }
    }

    static void OpenClips()
    {
        string clips = Optimizer.ClipsFolder();
        if (Directory.Exists(clips)) Bg.Open(clips);
        else Show(Info("GAME CLIPS", "No clips yet", Ok("NVIDIA saves Fortnite highlights here")));
    }

    static bool cleaning;

    // Temp cleanup on a background thread; done(freed bytes) runs back on the UI thread
    static void Cleanup(Action<double> done)
    {
        if (cleaning) return;
        cleaning = true;
        Bg.Run(() =>
        {
            double freed = Optimizer.Run();
            Bg.Post(() =>
            {
                cleaning = false;
                State.Set("last_cleanup", DateTime.UtcNow.Ticks);
                if (done != null) done(freed);
            });
        }, () => cleaning = false);
    }

    static void RunOptimize()
    {
        if (cleaning) return;
        PickerForm working = Info("OPTIMIZE", "Cleaning up…", Ok("Temp files over 3 days" + Dot + "clips over " + Optimizer.ClipDays + " days"));
        working.Group = "optimize";
        Show(working);
        Cleanup(freed => Show(OptimizeDone(freed)));
    }

    static PickerForm OptimizeDone(double freed)
    {
        int off = 0;
        foreach (ToggleSpec t in SystemSwitches()) { try { if (!t.Get()) off++; } catch { } }
        var rows = new List<Choice> { Ok("Old temp files and clips gone") };
        if (off > 0)
            rows.Add(new Choice("", off + " system tweak" + (off > 1 ? "s" : "") + " still off", "Open Settings › System", false, () => OpenPanel("system")));
        PickerForm f = Info("OPTIMIZED", Gb(freed) + " freed", rows.ToArray());
        f.Group = "optimize"; // replaces "Cleaning up…"
        return f;
    }

    static void StopTrip()
    {
        EndTrip();
        Show(Info("FULL CHARGE OFF", "Back to the " + Power.SavedLimit() + "% limit", Ok("Charge limit restored")));
    }

    // ---- Stay awake until downloads finish ----

    static void StartAwake()
    {
        Downloads.Start();
        RefreshTray();
        Show(Info("STAY AWAKE" + Dot + "DOWNLOADS", "Staying awake",
            Ok("Keep the lid open" + Dot + "hibernates when they finish"),
            new Choice("", "Cancel", "Sleep as usual", false, StopAwake)));
    }

    static void StopAwake()
    {
        Downloads.Stop();
        RefreshTray();
    }

    static PickerForm HibernateCountdown()
    {
        var now = new Choice("", "Hibernate now", "Saves everything" + Dot + "uses no battery", false,
            () => Hibernate(true));
        return new PickerForm("DOWNLOADS FINISHED", "Going to hibernate", new[] {
            now, new Choice("", "Stay awake", "Cancel" + Dot + "keep it on", false, () => { }) }, null)
            { IdleText = "Hibernating", TimeoutMs = 60000, TimeoutChoice = new Choice("", "", "", false, () => Hibernate(false)) };
    }

    // Finished while you're using it: just stop holding it awake
    static PickerForm DownloadsDone()
    {
        return Info("DOWNLOADS FINISHED", "All done", Ok("You're using it, so it stays on" + Dot + "sleeps as usual"));
    }

    // Nobody seems to be around: no mouse/keyboard for 5 minutes, nothing fullscreen, no sound playing.
    // (A game controller doesn't count as input to Windows, so the fullscreen and sound checks matter.)
    static bool Away(int idleSeconds)
    {
        return Native.IdleSeconds() >= idleSeconds && !Native.FullscreenApp() && !Audio.Playing();
    }

    // chosen = you pressed "Hibernate now"; otherwise the countdown ran out, so check once more you're still away
    static void Hibernate(bool chosen)
    {
        if (!chosen && !Away(60)) return;
        if (!Application.SetSuspendState(PowerState.Hibernate, false, false))
            Show(Info("HIBERNATE", "Couldn't hibernate", Ok("Hibernate may be turned off in Windows")));
    }

    // ---- Sleep check ----

    // A long gap between 30 s ticks means Windows was asleep (this app is paused in standby)
    static void CheckSleep(DateTime now, int temp)
    {
        TimeSpan gap = now - lastPulseAt;
        int pct = Native.Percent();
        bool ac = Native.OnAc();
        // Hot on waking: only report it if it's still hot 30 s later (the CPU spikes briefly right after waking)
        if (hotWakeGap != TimeSpan.Zero)
        {
            if (temp >= 65 && Feature.On("sleep")) Defer(SleepReport(hotWakeGap, 0, temp, false));
            hotWakeGap = TimeSpan.Zero;
        }
        if (lastPulseAt != DateTime.MinValue && gap > TimeSpan.FromMinutes(10))
        {
            activeSince = now;
            int lost = lastPulseAc || ac ? 0 : lastPulsePct - pct;
            bool drained = lost >= 5 && lost / gap.TotalHours >= 2; // normal standby is about 1% an hour
            if (drained && Feature.On("sleep")) Defer(SleepReport(gap, lost, temp, true));
            else if (temp >= 65) hotWakeGap = gap;
        }
        lastPulseAt = now;
        lastPulsePct = pct;
        lastPulseAc = ac;
    }

    static PickerForm SleepReport(TimeSpan gap, int lost, int temp, bool drained)
    {
        string overline = "SLEEP CHECK" + Dot + (drained ? "−" + lost + "% IN " + Session.Duration(gap.TotalMinutes).ToUpper() : temp + "°C ON WAKE");
        return new PickerForm(overline, drained ? "It didn't sleep well" : "It got hot while asleep", new[] {
            new Choice("", "See what kept it awake", "Opens Windows' sleep report", false, OpenSleepReport),
            Ok(drained ? "Normal is about 1% an hour" : "Let it fully sleep before bagging it") }, null, Ui.Amber, null)
            { IdleText = "Closing", TimeoutMs = 30000 };
    }

    static void OpenSleepReport()
    {
        string path = Path.Combine(Path.GetTempPath(), "sleep-report-" + Path.GetRandomFileName() + ".html"); // (fresh name, as above)
        Bg.Run(() =>
        {
            if (Bg.Tool("powercfg.exe", "/sleepstudy /duration 3 /output \"" + path + "\"", 60000) != null) Bg.Open(path); // opens in your browser
        });
    }

    // ---- Break reminder ----

    // After 2 hours of use without a 5-minute pause; waits until you leave a fullscreen game
    static void CheckBreak(DateTime now)
    {
        if (Native.IdleSeconds() >= 300) { activeSince = now; return; }
        if (!Feature.On("break") || now - activeSince < TimeSpan.FromHours(2) || now < breakSnoozedUntil || Busy() || Native.FullscreenApp()) return;
        breakSnoozedUntil = now.AddMinutes(30);
        Show(BreakPopup(now - activeSince));
    }

    static PickerForm BreakPopup(TimeSpan on)
    {
        return Info("BREAK TIME" + Dot + Session.Duration(on.TotalMinutes).ToUpper() + " ON SCREEN", "Rest your eyes a minute",
            new Choice("", "Taking a break", "Look at something far away for 20 seconds", false, () => { activeSince = DateTime.UtcNow; }),
            new Choice("", "Remind me in 30 min", "Keep going for now", false, () => { }));
    }

    // ---- Low disk space ----

    const int DiskLowGb = 20;
    static DateTime diskQuietUntil;

    // Checked every 5 minutes; at most once a day; waits until a fullscreen game or video ends
    static void CheckDisk(DateTime now)
    {
        if (!Feature.On("disk") || now < diskQuietUntil) return;
        double free;
        try { free = new DriveInfo("C").AvailableFreeSpace; } catch { return; }
        if (free >= DiskLowGb * 1073741824.0) return;
        diskQuietUntil = now.AddDays(1);
        Defer(LowDisk(free));
    }

    static PickerForm LowDisk(double free)
    {
        return Info("LOW DISK SPACE" + Dot + "C: " + Gb(free).ToUpperInvariant() + " FREE", "C: is almost full",
            new Choice("", "Optimize", "Temp files over 3 days" + Dot + "clips over " + Optimizer.ClipDays + " days", false, RunOptimize),
            new Choice("", "See what's using it", "Opens Windows storage settings", false, () => Bg.Open("ms-settings:storagesense")),
            new Choice("", "Not now", "Reminds you again tomorrow", false, () => { }));
    }

    // ---- Restart reminder ----

    const int RestartDays = 4;
    static DateTime restartSnoozedUntil;

    [DllImport("kernel32.dll")] static extern ulong GetTickCount64(); // since the last real boot, sleep included

    static double UptimeDays() { return GetTickCount64() / 86400000.0; }

    // Long sessions are what caused the stutter (10-28) and the torn audio (10-30). Only while you're at the
    // laptop, never over a fullscreen game; at most once a day.
    static void CheckRestart(DateTime now)
    {
        if (!Feature.On("restart") || now < restartSnoozedUntil || UptimeDays() < RestartDays) return;
        if (Native.IdleSeconds() > 120 || Busy() || Native.FullscreenApp()) return;
        restartSnoozedUntil = now.AddDays(1);
        Show(RestartReminder(UptimeDays()));
    }

    static PickerForm RestartReminder(double days)
    {
        return Info("RESTART REMINDER" + Dot + "ON FOR " + (int)days + " DAYS", "Time for a restart",
            Ok("Use Restart" + Dot + "Shut down doesn't clear memory"),
            new Choice("", "Remind me in 2 days", "Keep going for now", false, () => { restartSnoozedUntil = DateTime.UtcNow.AddDays(2); }));
    }

    // ---- Shader caches after GPU driver updates ----

    static PickerForm ShaderOffer(string newDriver)
    {
        // The last count (adding up every cache file here would stall the UI thread); a fresh count runs in the background
        if (shaderBytes < 0 || DateTime.UtcNow - sizesAt >= TimeSpan.FromMinutes(10)) CountSizes();
        string size = shaderBytes >= 0 ? Gb(shaderBytes) : "size being counted";
        return Info(newDriver != null ? "GPU DRIVER UPDATED" + Dot + newDriver : "SHADER CACHES" + Dot + size, "Clear the shader cache?",
            new Choice("", "Clear shader caches", "Fixes stutter after driver updates" + Dot + size, false, ClearShaders),
            new Choice("", "Not now", "Keep them", false, () => { }));
    }

    static void ClearShaders()
    {
        if (Shaders.GameRunning())
        {
            Show(Info("SHADER CACHES", "Close the game first", Ok("Its caches are in use while it runs")));
            return;
        }
        Bg.Run(() =>
        {
            double freed = Shaders.Clear();
            Bg.Post(() =>
            {
                sizesAt = DateTime.MinValue; // recount next time the panel opens
                Show(Info("SHADER CACHES CLEARED", Gb(freed) + " freed", Ok("The first match may hitch a little while they rebuild")));
            });
        });
    }

    // Every 30 min: a new NVIDIA driver since last time? (the first run just remembers the version)
    static void CheckDriver()
    {
        string v = Shaders.NvidiaDriver(), known = State.Get("nv_driver");
        if (v == null || v == known) return;
        if (known == null || !Feature.On("shaders")) { State.Set("nv_driver", v); return; }
        if (Busy() || Shaders.GameRunning()) return; // ask after the game
        State.Set("nv_driver", v);
        Show(ShaderOffer(v));
    }

    // ---- Pause when headphones disconnect ----

    // Output moved from headphones to the speakers: pause what's playing; mute if it's still loud
    static void OnOutputChanged(bool wasHeadphones)
    {
        if (!Feature.On("headphones") || !wasHeadphones || Audio.Headphones() || Native.FullscreenApp()) return;
        After(500, () => // let apps move their audio to the new output
        {
            if (!Audio.Playing()) return;
            Audio.PlayPause();
            After(1200, () =>
            {
                bool still = Audio.Playing();
                if (still) Audio.Muted = true;
                Show(HeadphonesGone(still));
            });
        });
    }

    static PickerForm HeadphonesGone(bool muted)
    {
        return Info("HEADPHONES DISCONNECTED", muted ? "Speakers muted" : "Paused your audio",
            muted ? new Choice("", "Unmute speakers", "Play it out loud", false, () => Audio.Muted = false)
                  : new Choice("", "Resume on speakers", "Play it out loud", false, Audio.PlayPause),
            Ok("Reconnect them to keep listening"));
    }

    // ---- Quiet wake ----

    static bool IsHome(string ssid)
    {
        return (";" + (State.Get("home_wifi") ?? "") + ";").IndexOf(";" + ssid + ";", StringComparison.Ordinal) >= 0;
    }

    // Newer Windows hides the network name from netsh until location access is allowed: then it's null and wifiNeedsLocation
    static volatile bool wifiNeedsLocation;
    static string WifiName()
    {
        string o = Bg.Tool("netsh.exe", "wlan show interfaces", 5000) ?? "";
        Match m = Regex.Match(o, "^\\s*SSID\\s*:\\s*(.+?)\\s*$", RegexOptions.Multiline);
        if (m.Success) { wifiNeedsLocation = false; return m.Groups[1].Value; }
        bool blocked = o.IndexOf("location", StringComparison.OrdinalIgnoreCase) >= 0;
        if (blocked && !wifiNeedsLocation) Log.Write("wifi: the network name needs location access");
        wifiNeedsLocation = blocked;
        return null;
    }

    // Screen back on after 10+ minutes, on battery, through the speakers: mute first, then check where we are
    static void QuietWake()
    {
        if (!Feature.On("quiet") || Native.OnAc() || Audio.Headphones() || Audio.Muted) return;
        Audio.Muted = true;
        WaitForWifi(10);
    }

    // Wi-Fi reconnects a few seconds after waking (netsh runs in the background, not on the UI thread)
    static void WaitForWifi(int triesLeft)
    {
        Bg.Run(() =>
        {
            string ssid = WifiName();
            Bg.Post(() =>
            {
                if (ssid != null && IsHome(ssid)) { Audio.Muted = false; return; }
                if (ssid == null && triesLeft > 0 && !wifiNeedsLocation) { After(2000, () => WaitForWifi(triesLeft - 1)); return; }
                Show(QuietWakePopup(ssid));
            });
        });
    }

    static PickerForm QuietWakePopup(string ssid)
    {
        var choices = new List<Choice> { new Choice("", "Unmute", "Sound back on", false, () => Audio.Muted = false) };
        if (ssid == null && wifiNeedsLocation)
            choices.Add(new Choice("", "Allow location", "Windows shows the Wi-Fi name only then, so home can be known", false, () => Bg.Open("ms-settings:privacy-location")));
        if (ssid != null)
            choices.Add(new Choice("", "This is home", "Never mute on " + ssid, false, () =>
            {
                string list = State.Get("home_wifi");
                State.Set("home_wifi", string.IsNullOrEmpty(list) ? ssid : list + ";" + ssid);
                Audio.Muted = false;
            }));
        return Info("QUIET WAKE" + Dot + (ssid != null ? ssid.ToUpperInvariant() : wifiNeedsLocation ? "WI-FI NAME HIDDEN" : "NO WI-FI"), "Speakers muted", choices.ToArray());
    }

    // ---- Full charge for a trip ----

    static void RefreshTray() { if (tray != null) tray.Update(-1); }

    static PickerForm TripPopup()
    {
        int limit = Power.SavedLimit();
        return Info("FULL CHARGE" + Dot + "LIMIT 100%", "Charging for a trip",
            Ok("Back to " + limit + "% when you plug in after the trip"),
            new Choice("", "Undo", "Keep the " + limit + "% limit", false, EndTrip));
    }

    static void StartTrip()
    {
        State.Set("trip_start", DateTime.UtcNow.Ticks);
        State.Set("trip_unplug", null);
        Power.Reapply();
        RefreshTray();
        Show(TripPopup());
    }

    static void EndTrip()
    {
        State.Set("trip_start", null);
        State.Set("trip_unplug", null);
        Power.Release();
        RefreshTray();
    }

    // Plugged in after at least 30 min away = the trip is over
    static bool TripOnPlug()
    {
        DateTime unplugged = State.Time("trip_unplug");
        if (!Power.TripActive || unplugged == DateTime.MinValue) return false;
        if (DateTime.UtcNow - unplugged >= TimeSpan.FromMinutes(30)) { EndTrip(); return true; }
        State.Set("trip_unplug", null);
        return false;
    }

    // ---- Battery calibration: charge to 100%, run down to ~5%, charge to 100% ----

    static PickerForm CalibConfirm()
    {
        int h = Power.Health();
        return Info("BATTERY CALIBRATION" + (h > 0 ? Dot + "HEALTH " + h + "%" : ""), "Recalibrate the gauge",
            new Choice("", "Start calibration", "About a day" + Dot + "full charge, run down, full charge", false, CalibStart),
            new Choice("", "Not now", "Nothing changes", false, () => { }));
    }

    static PickerForm CalibPopup(int step, bool ac, int pct)
    {
        string overline = "CALIBRATION" + Dot + "STEP " + step + " OF 3" + Dot + pct + "%";
        var cancel = new Choice("", "Cancel calibration", "Back to the " + Power.SavedLimit() + "% limit", false, CalibCancel);
        if (step == 1)
            return Info(overline, "Charge it to 100%", Ok(ac ? "Limit raised to 100%" + Dot + "keep it plugged in" : "Plug in and leave it until it's full"), cancel);
        if (step == 2)
            return Info(overline, ac ? "Unplug and use it to 5%" : "Use it down to 5%", Ok("Use it normally, in one go" + Dot + "I'll say when"), cancel);
        return Info(overline, ac ? "Charge it back to 100%" : "Plug in now", Ok(ac ? "Leave it charging until it's full" : "Then leave it charging until it's full"), cancel);
    }

    static PickerForm CalibPopup() { return CalibPopup(Power.CalibStep, Native.OnAc(), Native.Percent()); }

    static PickerForm CalibDone(int before, int after)
    {
        string verdict = before <= 0 || after <= 0 ? "Gauge refreshed"
            : after - before >= 8 ? "It was the gauge, not real wear"
            : after < 60 ? "Still worn" + Dot + "worth an ASUS warranty check"
            : "Gauge refreshed" + Dot + "this is the real health";
        string result = before > 0 && after > 0 ? before + "% → " + after + "%" : after + "%";
        State.Set("last_calib", result + " (" + DateTime.Now.ToString("d MMM", CultureInfo.InvariantCulture) + ")");
        var f = Info("CALIBRATION DONE" + Dot + "LIMIT BACK TO " + Power.SavedLimit() + "%", "Battery health " + result, Ok(verdict));
        f.TimeoutMs = 120000;
        return f;
    }

    static void CalibStart()
    {
        State.Set("trip_start", null);
        State.Set("trip_unplug", null);
        State.Set("calib_before", Power.Health());
        State.Set("calib_full", null);
        State.Set("calib_step", 1);
        Power.Reapply();
        RefreshTray();
        if (!CalibAdvance(true)) Show(CalibPopup());
    }

    static void CalibCancel()
    {
        State.Set("calib_step", null);
        State.Set("calib_full", null);
        Power.Release();
        RefreshTray();
    }

    // Moves to the next step when its goal is reached; true if it did. You started it = show now;
    // otherwise the step popup waits for you to leave a fullscreen game or close another popup.
    static bool CalibAdvance(bool youStartedIt)
    {
        int step = Power.CalibStep;
        if (step == 0) return false;
        Action<PickerForm> present = youStartedIt ? (Action<PickerForm>)Show : Defer;
        Native.BatteryState b = Native.Battery();
        int pct = Native.Percent();
        bool ac = b.AcOnLine != 0;
        bool full = ac && (pct >= 100 || (pct >= 99 && b.Charging == 0));

        if (step == 1 && full) { State.Set("calib_step", 2); present(CalibPopup()); return true; }
        if (step == 2 && !ac && pct <= 6) { State.Set("calib_step", 3); present(CalibPopup()); return true; }
        if (step == 3)
        {
            if (full && State.Time("calib_full") == DateTime.MinValue) State.Set("calib_full", DateTime.UtcNow.Ticks);
            DateTime fullAt = State.Time("calib_full");
            // Give the gauge 15 minutes at full to settle its new capacity
            if (fullAt != DateTime.MinValue && (!ac || DateTime.UtcNow - fullAt >= TimeSpan.FromMinutes(15)))
            {
                int before = (int)State.Long("calib_before");
                State.Set("calib_step", null);
                State.Set("calib_full", null);
                Power.Release();
                RefreshTray();
                present(CalibDone(before, Power.Health()));
                return true;
            }
        }
        return false;
    }

    // Plugging in during the run-down: either it's done (slept/hibernated near empty) or it's paused
    static PickerForm CalibOnPlug()
    {
        if (Power.CalibStep != 2) return null;
        if (Native.Percent() <= 8) State.Set("calib_step", 3);
        return CalibPopup();
    }

    // ---- Events ----

    static void ReapplyIn(int ms)
    {
        After(ms, Power.Reapply);
    }

    static void OnSource(bool ac, System.Windows.Forms.Timer delay)
    {
        pluggedIn = ac;
        warnedWeak = false;
        // A low-battery or weak-charger popup still waiting out a game is about the old power source: stale now
        deferred.RemoveAll(f => f.Group == "battery");
        if (ac)
        {
            warned20 = warned10 = false;
            pendingStats = Session.End();
            limitRestored = TripOnPlug();
        }
        else
        {
            Session.Start();
            if (Power.TripActive) State.Set("trip_unplug", DateTime.UtcNow.Ticks);
        }
        // G-Helper puts its own limit back on every power change
        if (Power.Held) { ReapplyIn(6000); ReapplyIn(20000); }
        delay.Stop();
        delay.Start();
    }

    static void OnSourceSettled()
    {
        PickerForm calib = pluggedIn ? CalibOnPlug() : null;
        if (calib != null) Defer(calib);
        // No mode popup over a fullscreen game (it would be out of date by the time you saw it)
        else if (!Feature.On("plug") || panel != null || Native.FullscreenApp()) { }
        else if (pluggedIn) Show(PluggedIn("Charger connected", pendingStats, limitRestored));
        else Show(Unplugged("Charger disconnected"));
        Slash.Play(pluggedIn ? Slash.Loading : Slash.Flux); // after G-Helper has applied its own lighting for the new power source
        pendingStats = null;
        limitRestored = false;
        RefreshTray();
    }

    static void OnPercent(int oldPct, int pct)
    {
        Native.BatteryState b = Native.Battery();
        bool draining = b.Rate < 0 && b.Rate != int.MinValue;
        if (b.AcOnLine == 0 && draining) BatteryStats.Sample(GHelper.ActiveMode(), -b.Rate / 1000.0);
        if (CalibAdvance(false)) return;
        if (!Feature.On("battery")) { }
        else if (b.AcOnLine == 0)
        {
            if (Power.CalibStep == 2) return; // running it down on purpose
            if (!warned20 && oldPct > 20 && pct <= 20) { warned20 = true; Defer(LowBattery(pct, b.RemainingCapacity)); }
            else if (!warned10 && oldPct > 10 && pct <= 10)
            {
                warned10 = true;
                deferred.RemoveAll(f => f.Group == "battery"); // the queued 20% one would show after this with old numbers
                Show(LowBattery(pct, b.RemainingCapacity));
            }
        }
        else if (!warnedWeak && pct < oldPct && draining)
        {
            warnedWeak = true;
            Defer(WeakCharger(pct));
        }
        RefreshTray();
    }

    // Every 30 s: temperature, tray, holds, trip expiry, calibration progress
    static void OnPulse()
    {
        pulses++;
        DateTime now = DateTime.UtcNow;
        lastTemp = Atk.CpuTemp();
        RecordTemp(lastTemp);
        CheckSleep(now, lastTemp);
        tray.Update(lastTemp);
        if (pulses % 10 == 0) Power.Reapply();
        if (Power.TripActive && pluggedIn && now - State.Time("trip_start") > TimeSpan.FromHours(36)) EndTrip();
        if (Downloads.Finished())
        {
            Downloads.Stop();
            RefreshTray();
            Slash.Play(Slash.BitStream);
            if (Away(300)) Show(HibernateCountdown());
            else if (!Native.FullscreenApp()) Show(DownloadsDone());
        }
        if (!Busy()) CalibAdvance(false);
        if (deferred.Count > 0 && !Busy() && !Native.FullscreenApp())
        {
            var waiting = deferred.ToArray();
            deferred.Clear();
            foreach (PickerForm f in waiting) Show(f);
        }
        CheckHeat(lastTemp);
        CheckMemory();
        if (Native.FullscreenApp()) lastGameAt = now;
        if (pulses % 2 == 0) CheckGpu();
        if (pulses % 60 == 1) CheckDriver();
        CheckBreak(now);
        if (pulses % 10 == 5) CheckDisk(now);
        if (pulses % 10 == 9) CheckRestart(now);
        CheckDim();
        Snippets.Refresh();
        // Weekly cleanup: only when plugged in, nothing fullscreen and you've been away 5 minutes
        if (pulses % 10 == 7 && Feature.On("cleanup", false) && now - State.Time("last_cleanup") > TimeSpan.FromDays(7) &&
            Native.OnAc() && Native.IdleSeconds() >= 300 && !Native.FullscreenApp())
            Cleanup(null);
        // Game clips older than 5 days: checked once a day, never while a game is fullscreen
        if (pulses % 10 == 3 && !clipCleaning && now - State.Time("last_clip_cleanup") > TimeSpan.FromDays(1) && !Native.FullscreenApp())
            CleanClips();
        TaskbarRescue();
    }

    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);

    // Glass hides the Windows taskbar while it runs and shows it again when it quits. If Glass was killed or
    // crashed (so it couldn't), this brings the taskbar back within 30 s.
    static void TaskbarRescue()
    {
        if (GlassRunning()) return;
        IntPtr bar = Native.FindWindow("Shell_TrayWnd", null);
        if (bar != IntPtr.Zero && !IsWindowVisible(bar)) ShowWindow(bar, 8); // SW_SHOWNA
        GlassRescue();
    }

    static DateTime glassRestartAt;
    static int glassRestarts;

    // Glass died without being quit (a crash, or killed): start it again, so its tray, menu bar and notification
    // banners (Windows' own are switched off while Glass runs) come back. It's started through its logon task
    // ("Glass Desktop", admin like at sign-in). Glass writes quit=1 when you Quit it on purpose. At most 3 tries
    // in 10 minutes.
    static void GlassRescue()
    {
        try
        {
            string dir = Path.Combine(Path.GetDirectoryName(Application.ExecutablePath), "Glass");
            string exe = Path.Combine(dir, "Glass.exe"), file = Path.Combine(dir, "glass-settings.txt");
            if (!File.Exists(exe) || !File.Exists(file) || Array.IndexOf(File.ReadAllLines(file), "quit=1") >= 0) return;
            if (DateTime.UtcNow - glassRestartAt > TimeSpan.FromMinutes(10)) glassRestarts = 0;
            if (glassRestarts >= 3) return;
            glassRestarts++;
            glassRestartAt = DateTime.UtcNow;
            using (Process p = Process.Start(new ProcessStartInfo("schtasks.exe", "/run /tn \"Glass Desktop\"") { UseShellExecute = false, CreateNoWindow = true }))
            {
                if (p.WaitForExit(3000) && p.ExitCode == 0) return; // (runs on the UI timer: short wait, schtasks answers at once)
            }
            // The task is missing or failed: start it the plain way (as the normal user) so it still comes back
            Log.Write(new Exception("Glass Desktop task didn't run; started Glass directly"));
            using (Process.Start("explorer.exe", "\"" + exe + "\"")) { }
        }
        catch (Exception e) { Log.Write(e); }
    }

    static bool clipCleaning;

    static void CleanClips()
    {
        clipCleaning = true;
        Bg.Run(() =>
        {
            Optimizer.CleanClips();
            Bg.Post(() =>
            {
                clipCleaning = false;
                State.Set("last_clip_cleanup", DateTime.UtcNow.Ticks);
            });
        }, () => clipCleaning = false);
    }

    // A popup or the panel is up, or a check is mid-way
    static bool Busy() { return open != null || panel != null || sampling; }

    // Alerts when RAM stays at 90%+ for a minute (that's when games and apps start to stutter)
    static void CheckMemory()
    {
        int load = Native.MemoryLoad();
        if (load < 0) return;
        if (load < 82) memArmed = true;
        memCount = load >= 90 ? memCount + 1 : 0;
        if (memCount < 2 || !memArmed || !Feature.On("memory") || Busy() || DateTime.UtcNow < memQuietUntil || Native.FullscreenApp()) return;
        memArmed = false;
        memCount = 0;
        memQuietUntil = DateTime.UtcNow.AddMinutes(30);
        Native.EcoQoS(false);
        Show(LowMemory(load, Hogs.ByMemory(2)));
        Slash.Play(Slash.Hazard);
    }

    // Every minute: an everyday app keeping the RTX 4070 awake (not while gaming fullscreen)
    static DateTime lastGameAt;

    static void CheckGpu()
    {
        if (!Feature.On("gpu") || GHelper.ConfigInt("gpu_mode", 1) == 0) return; // Eco: the RTX 4070 is switched off
        // Checked first: reading the GPU counters during a game can cause a frame hitch. Quiet for 15 minutes
        // after a game too (lastGameAt is set every pulse), so its helpers aren't mistaken for idle apps.
        if (Native.FullscreenApp() || Busy() || DateTime.UtcNow - lastGameAt < TimeSpan.FromMinutes(15)) return;
        Hog hog = GpuWatch.Find();
        if (hog == null) return;
        GpuWatch.Snooze(hog.Name);
        Show(GpuAwake(hog));
    }

    // Alerts when the CPU sits near its limit for 2 minutes and you're not gaming
    static void CheckHeat(int temp)
    {
        if (temp <= 0) return;
        int mode = GHelper.ActiveMode();
        int hot = Math.Max(80, GHelper.ConfigInt("cpu_temp_" + mode, 95) - 3);
        if (temp < hot - 8) hotArmed = true;
        hotCount = temp >= hot ? hotCount + 1 : 0;
        if (hotCount < 4 || !hotArmed || !Feature.On("heat") || Busy() || mode == 1 ||
            DateTime.UtcNow < hotQuietUntil || Native.FullscreenApp()) return;

        sampling = true;
        Native.EcoQoS(false);
        Dictionary<string, double> before = Hogs.Snapshot();
        var t = new System.Windows.Forms.Timer { Interval = 3000 };
        t.Tick += (s, e) =>
        {
            t.Stop();
            t.Dispose();
            sampling = false;
            // Something else came up in these 3 seconds (a popup, the panel, a game): try again later
            if (open != null || panel != null || Native.FullscreenApp()) { Native.EcoQoS(open == null && panel == null); return; }
            double total;
            Hog hog = Hogs.Top(before, Hogs.Snapshot(), 3, out total);
            hotArmed = false;
            hotCount = 0;
            hotQuietUntil = DateTime.UtcNow.AddMinutes(20);
            Show(Hot(Math.Max(temp, Atk.CpuTemp()), total >= 15 && hog != null && hog.Cpu >= 8 ? hog : null));
            Slash.Play(Slash.Hazard);
        };
        t.Start();
    }

    static void Save(PickerForm f, string dir, string name)
    {
        f.PreviewGlass(); // the glass is normally captured when it slides in
        using (f) using (Bitmap b = f.Snapshot()) b.Save(Path.Combine(dir, name), ImageFormat.Png);
    }

    static void Render(string dir)
    {
        Native.BatteryState s = Native.Battery();
        Save(Unplugged("Charger disconnected"), dir, "battery.png");
        Save(PluggedIn("Charger connected", new[] { "2h 40m", "ON BATTERY", "52%", "BATTERY USED", "11 W", "AVG DRAW" }, true), dir, "plugged.png");
        Save(LowBattery(20, s.MaxCapacity * 0.2), dir, "low.png");
        Save(WeakCharger(Native.Percent()), dir, "weak.png");
        Save(Hot(93, new Hog { Name = "chrome", Label = "Google Chrome", Cpu = 38, Closable = true }), dir, "hot.png");
        Save(Hot(91, null), dir, "hot-idle.png");
        Save(LowMemory(92, new List<Hog> {
            new Hog { Name = "chrome", Label = "Google Chrome", Bytes = 9.2 * 1073741824 },
            new Hog { Name = "Discord", Label = "Discord", Bytes = 1.4 * 1073741824 } }), dir, "memory.png");
        Save(LowMemory(Native.MemoryLoad(), Hogs.ByMemory(2)), dir, "memory-live.png");
        Save(GpuAwake(new Hog { Name = "chrome", Label = "Google Chrome", Path = "x" }), dir, "gpu.png");
        Save(TripPopup(), dir, "trip.png");
        Save(HibernateCountdown(), dir, "hibernate.png");
        Save(SleepReport(TimeSpan.FromMinutes(190), 14, 52, true), dir, "sleep.png");
        Save(BreakPopup(TimeSpan.FromMinutes(125)), dir, "break.png");
        Save(LowDisk(18.4 * 1073741824), dir, "low-disk.png");
        Save(RestartReminder(4.3), dir, "restart.png");
        Save(ShaderOffer(Shaders.NvidiaDriver()), dir, "shaders.png");
        CountSizes();
        foreach (string view in new[] { "home", "alerts", "system" })
            using (var p = new ControlPanel(PanelContent(), view))
            using (Bitmap b = p.Snapshot()) b.Save(Path.Combine(dir, "panel-" + view + ".png"), ImageFormat.Png);
        // The home page in each mode's colour
        foreach (string mode in new[] { "Silent", "Plugged In", "Turbo", "Max Battery" })
        {
            Ui.SetAccent(Ui.ModeColor(mode));
            using (var p = new ControlPanel(PanelContent(), "home"))
            using (Bitmap b = p.Snapshot()) b.Save(Path.Combine(dir, "panel-home-" + mode.Replace(" ", "").ToLowerInvariant() + ".png"), ImageFormat.Png);
        }
        // Bluetooth battery chips (sample values; the live ones need the devices connected)
        Ui.SetAccent(Ui.ModeColor("Plugged In"));
        PanelModel bt = PanelContent();
        bt.Chips = () => new[] { "Snippets on", "WH-1000XM5 80%", "Controller 77%" };
        using (var p = new ControlPanel(bt, "home"))
        using (Bitmap b = p.Snapshot()) b.Save(Path.Combine(dir, "panel-home-bluetooth.png"), ImageFormat.Png);
        Ui.SetAccent(Ui.Red);
        Save(OptimizeDone(1.4 * 1073741824), dir, "optimized.png");
        Save(HeadphonesGone(false), dir, "headphones.png");
        Save(QuietWakePopup("Starbucks WiFi"), dir, "quiet-wake.png");
        using (var p = new ControlPanel(PanelContent(), "sound"))
        using (Bitmap b = p.Snapshot()) b.Save(Path.Combine(dir, "panel-sound.png"), ImageFormat.Png);
        Save(Info("FORCE CLOSE", "Google Chrome is responding",
            new Choice("", "Force close anyway", "Anything unsaved in it is lost", false, () => { }),
            new Choice("", "Leave it open", "Nothing changes", false, () => { })), dir, "force-close.png");
        Save(Info("WI-FI FIX", "Back online", Ok("Connected to Home5G")), dir, "wifi.png");
        Save(Info("AUDIO FIX", "Sound is back", Ok("Playing through Speakers (Realtek(R) Audio)")), dir, "audio-fix.png");
        using (var n = new NoteForm()) using (Bitmap b = n.Snapshot()) b.Save(Path.Combine(dir, "note.png"), ImageFormat.Png);
        File.WriteAllText(Path.Combine(dir, "audio.txt"), "headphones=" + Audio.Headphones() + " muted=" + Audio.Muted +
            " playing=" + Audio.Playing() + " wifi=" + WifiName() + " driver=" + Shaders.NvidiaDriver() + " slash=" + Slash.Present() +
            " autohide=" + Tweaks.TaskbarAutoHide + " lockoff=" + Tweaks.ScreenOffAfterLock + " dark=" + Tweaks.DarkMode);
        Save(CalibConfirm(), dir, "calib-start.png");
        Save(CalibPopup(2, true, 100), dir, "calib-2.png");
        Save(CalibPopup(3, false, 6), dir, "calib-3.png");
        string lastCalib = State.Get("last_calib");
        Save(CalibDone(51, 74), dir, "calib-done.png");
        State.Set("last_calib", lastCalib);

        int size = 64, i = 0;
        string[] modes = { "Silent", "Balanced", "Turbo", "Plugged In", "Max Battery" };
        using (var strip = new Bitmap(size * modes.Length * 2 + 8, size * 2 + 8))
        using (Graphics g = Graphics.FromImage(strip))
        {
            g.FillRectangle(Brushes.Black, 0, 0, strip.Width, size + 4);
            g.FillRectangle(Brushes.WhiteSmoke, 0, size + 4, strip.Width, size + 4);
            foreach (string m in modes)
            {
                for (int held = 0; held < 2; held++, i++)
                {
                    Color dot = held == 1 ? (i % 4 == 1 ? Color.White : Ui.Amber) : Color.Empty;
                    using (Bitmap dark = Tray.DrawIcon(size, GHelper.ModeGlyph(m), false, dot, Ui.ModeColor(m))) g.DrawImage(dark, 4 + i * size, 2);
                    using (Bitmap light = Tray.DrawIcon(size, GHelper.ModeGlyph(m), true, dot, Ui.ModeColor(m))) g.DrawImage(light, 4 + i * size, size + 6);
                }
            }
            strip.Save(Path.Combine(dir, "tray-icons.png"), ImageFormat.Png);
        }
        using (var t = new Tray(false))
        {
            t.OpenPanel = t.OpenSettings = t.Quit = () => { };
            using (Bitmap b = t.SnapshotMenu()) b.Save(Path.Combine(dir, "menu.png"), ImageFormat.Png);
        }
    }

    [STAThread]
    static void Main(string[] args)
    {
        // An unexpected error is logged to errors.log and the app keeps running (no crash dialog)
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.CatchException);
        Application.ThreadException += (s, e) => Log.Write(e.Exception);
        AppDomain.CurrentDomain.UnhandledException += (s, e) => Log.Write(e.ExceptionObject);
        Native.SetProcessDPIAware();
        using (Graphics g = Graphics.FromHwnd(IntPtr.Zero)) Ui.K = g.DpiX / 96f;
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Ui.Init();
        Ui.Glass = Feature.On("glass");

        if (args.Length >= 2 && args[0] == "--render") { State.ReadOnly = true; Render(args[1]); return; }
        if (args.Length >= 1 && args[0] == "--preview")
        {
            foreach (PickerForm f in new[] { Unplugged("Charger disconnected"), PluggedIn("Charger connected", null, false) })
            {
                f.FormClosed += (o, e) => Application.ExitThread();
                f.Show();
                Application.Run();
            }
            return;
        }

        bool created;
        Mutex mutex;
        try { mutex = new Mutex(true, "Local\\GHelperModePicker", out created); }
        catch (UnauthorizedAccessException) { return; } // already running (as admin); a normal double-click can't open its lock
        using (mutex)
        {
            if (!created) return;
            Native.EcoQoS(true);

            pluggedIn = Native.OnAc();
            if (pluggedIn) Session.Discard();
            else if (!Session.Running) Session.Start();

            var watcher = new PowerWatcher();
            var delay = new System.Windows.Forms.Timer { Interval = 3000 }; // let G-Helper apply its automatic mode first, so the popup shows the real one
            var pulse = new System.Windows.Forms.Timer { Interval = 30000 };

            // Background work goes through this from here on (set before the tray: its first update starts accent work)
            var sync = new Control();
            IntPtr syncHandle = sync.Handle;
            Bg.Ui = sync;

            WindowsAccent.Enabled = true; // before the tray's first update, which applies the current mode's colour
            tray = new Tray(true);
            tray.OpenPanel = () => OpenPanel("home");
            tray.OpenSettings = () => OpenPanel("alerts");
            tray.Quit = () =>
            {
                Downloads.Stop();
                Audio.StopWatching();
                Snippets.Stop();
                Undim();
                foreach (IntPtr w in new List<IntPtr>(pinned.Keys)) Unpin(w);
                tray.Dispose();
                Application.Exit();
            };

            Tweaks.Warm();
            // Glass's Games app ("Gaming" button on a game): switch to Gaming only when that button is clicked.
            // Same switch as the Gaming choice in the popups (Balanced + RTX on)
            try
            {
                EventWaitHandle gamingAsk = GamingEvent(@"Local\ModePickerGaming");
                ThreadPool.RegisterWaitForSingleObject(gamingAsk, (o, timedOut) =>
                    sync.BeginInvoke(new Action(() => GHelper.ModeAndGpu(0, GHelper.GpuStandard))), null, -1, false);
            }
            catch (Exception e) { Log.Write(e); }
            // Follow mode changes made in G-Helper (it rewrites its config on every change)
            var settle = new System.Windows.Forms.Timer { Interval = 800 };
            settle.Tick += (s, e) => { settle.Stop(); tray.Update(-1); };
            FileSystemWatcher config = null;
            try
            {
                config = new FileSystemWatcher(Path.GetDirectoryName(GHelper.ConfigPath), "config.json")
                { NotifyFilter = NotifyFilters.LastWrite, SynchronizingObject = sync };
                config.Changed += (s, e) => { settle.Stop(); settle.Start(); };
                FileSystemWatcher watching = config;
                config.Error += (s, e) => // overflowed or the folder was recreated: start watching again
                {
                    try { watching.EnableRaisingEvents = false; watching.EnableRaisingEvents = true; } catch (Exception ex) { Log.Write(ex); }
                };
                config.EnableRaisingEvents = true;
            }
            catch (Exception e) { Log.Write(e); }

            watcher.SourceChanged += ac => OnSource(ac, delay);
            delay.Tick += (s, e) => { delay.Stop(); OnSourceSettled(); };
            watcher.PercentChanged += OnPercent;
            watcher.Resumed += () => { hotCount = 0; if (Power.Held) ReapplyIn(10000); };
            watcher.Hotkey += id =>
            {
                if (id == PowerWatcher.KeyNote) OpenNoteBox();
                else if (id == PowerWatcher.KeyPin) TogglePin();
                else if (id == PowerWatcher.KeyForceClose) ForceClose();
                else if (id == PowerWatcher.KeySearch) SearchSelection();
            };
            watcher.DisplayChanged += on =>
            {
                if (!on) { displayOffAt = DateTime.UtcNow; return; }
                if (displayOffAt != DateTime.MinValue && DateTime.UtcNow - displayOffAt >= TimeSpan.FromMinutes(10)) QuietWake();
                displayOffAt = DateTime.MinValue;
            };
            Audio.OutputChanged += OnOutputChanged;
            Audio.Watch();
            pulse.Tick += (s, e) => OnPulse();
            pulse.Start();

            // G-Helper applies its saved limit at startup and again at shutdown; keep a hold through both
            if (Power.Held) { ReapplyIn(30000); ReapplyIn(90000); }
            Snippets.Refresh();
            SystemEvents.SessionEnded += (s, e) => Power.Reapply();

            Native.TrimMemory();
            Application.Run();
            GC.KeepAlive(watcher);
            GC.KeepAlive(config);
        }
    }
}
