// Glass's front end for ShareX (https://getsharex.com): Glass starts the INSTALLED ShareX.exe as a separate program with
// its documented command-line actions (-RectangleRegion, -ScreenRecorder ...) and watches its output folder. No ShareX
// code is in Glass (ShareX is GPL-3, Glass is a public repo), and Glass never installs it: when it's missing the toolbar
// shows the winget command for the owner to run.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows.Threading;

namespace Glass
{
    public enum ShotMode { Area, Window, Screen, Record, Scrolling, Text }

    public static class ShareX
    {
        public const string InstallCommand = "winget install ShareX.ShareX";

        // ShareX's own names for what to do (its "hotkey actions": the command line takes any of them as -Name)
        public static string Action(ShotMode m)
        {
            switch (m)
            {
                case ShotMode.Window: return "ActiveWindow";
                case ShotMode.Screen: return "PrintScreen";
                case ShotMode.Record: return "ScreenRecorder";
                case ShotMode.Scrolling: return "ScrollingCapture";
                case ShotMode.Text: return "OCR";
                default: return "RectangleRegion";
            }
        }

        public static string Args(ShotMode m) { return "-" + Action(m); }
        public static string StopArgs { get { return "-StopScreenRecording"; } }
        public static string OpenFolderArgs { get { return "-OpenScreenshotsFolder"; } }
        public static string EditorArgs(string file) { return "-ImageEditor " + Quote(file); }
        public static string UploadArgs(string file) { return Quote(file); } // a bare file path = upload it with ShareX's own settings
        static string Quote(string path) { return "\"" + path.Replace("\"", "") + "\""; }

        // ---- finding it
        static string exe;
        public static string Exe
        {
            get
            {
                if (exe != null && File.Exists(exe)) return exe;
                exe = null;
                var tries = new List<string>();
                foreach (var root in new[] { Microsoft.Win32.Registry.LocalMachine, Microsoft.Win32.Registry.CurrentUser })
                    try { using (var k = root.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\ShareX.exe")) if (k != null) tries.Add(k.GetValue(null) as string); } catch { }
                foreach (var env in new[] { Environment.SpecialFolder.ProgramFiles, Environment.SpecialFolder.ProgramFilesX86, Environment.SpecialFolder.LocalApplicationData })
                {
                    string b = Environment.GetFolderPath(env);
                    if (b.Length > 0) tries.Add(Path.Combine(b, env == Environment.SpecialFolder.LocalApplicationData ? @"Programs\ShareX\ShareX.exe" : @"ShareX\ShareX.exe"));
                }
                foreach (string t in tries)
                    if (!string.IsNullOrEmpty(t) && File.Exists(t.Trim('"'))) return exe = t.Trim('"');
                return null;
            }
        }

        public static bool Installed { get { return Exe != null; } }

        // Starts it as you (Glass is admin: an admin ShareX couldn't be dragged into other apps). false: not installed or refused
        public static bool Run(string args)
        {
            string e = Exe;
            return e != null && Native.RunAsUser(e, args);
        }

        // ---- where it saves: <personal folder>\Screenshots (a sub-folder per month), unless the owner chose a folder
        public static string PersonalFolder()
        {
            foreach (var root in new[] { Microsoft.Win32.Registry.LocalMachine, Microsoft.Win32.Registry.CurrentUser })
                try
                {
                    using (var k = root.OpenSubKey(@"SOFTWARE\ShareX"))
                    {
                        string p = k == null ? null : k.GetValue("PersonalPath") as string;
                        if (!string.IsNullOrWhiteSpace(p)) return Environment.ExpandEnvironmentVariables(p);
                    }
                }
                catch { }
            // ShareX's docs say %UserProfile%\Documents\ShareX; Windows' Documents can be moved (OneDrive): the one that exists wins
            string moved = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "ShareX");
            string plain = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), @"Documents\ShareX");
            return !Directory.Exists(moved) && Directory.Exists(plain) ? plain : moved;
        }

        // ShareX started to the tray at once (no window), so the first capture doesn't wait for it to start. Only if it isn't running
        // Off the UI thread (a process list and a shell call); not over a game (Glass restarts when one starts: nothing to warm for). STA: the shell call is COM
        public static void Warm()
        {
            if (Glass.Focus.GameHold() != null) return;
            var t = new System.Threading.Thread(() =>
            {
                try { if (Installed && Process.GetProcessesByName("ShareX").Length == 0) Run("-silent"); }
                catch (Exception) { }
            }) { IsBackground = true, Name = "sharex warm" };
            t.SetApartmentState(System.Threading.ApartmentState.STA);
            t.Start();
        }

        // ---- a ShareX freshly installed uploads every capture (After capture tasks: "Upload image to host"). That is the owner's call, per file, with the thumbnail's Upload button
        // json: ApplicationConfig.json's text (null: none, so ShareX's defaults). Pure, for the self-check
        public static bool UploadsEveryCapture(string json)
        {
            if (json == null) return true;
            Match m = Regex.Match(json, "\"AfterCaptureJob\"\\s*:\\s*\"([^\"]*)\"");
            return !m.Success || m.Groups[1].Value.IndexOf("UploadImageToHost", StringComparison.OrdinalIgnoreCase) >= 0;
        }

        static bool hinted;

        // ShareX for this capture? Pictures only when it won't upload them by itself; otherwise the caller falls back to Snipping Tool, with a hint (once)
        public static bool Usable(ShotMode m)
        {
            if (!Installed) return false;
            if (m == ShotMode.Record || m == ShotMode.Text) return true;
            string json = null;
            try { string f = Path.Combine(PersonalFolder(), "ApplicationConfig.json"); if (File.Exists(f)) json = File.ReadAllText(f); } catch { }
            if (!UploadsEveryCapture(json)) return true;
            if (!hinted)
            {
                hinted = true;
                Banner.Pop(new Note { App = "ShareX", Title = "ShareX would upload every screenshot", Body = "Turn off \"Upload image to host\" in ShareX > After capture tasks. Snipping Tool is used until then; the thumbnail's Upload button still uploads one.", When = DateTime.Now });
            }
            return false;
        }

        // configJson: ApplicationConfig.json's text (null: none). Pure, for the self-check
        public static string FolderFrom(string personal, string configJson)
        {
            if (configJson != null && Regex.IsMatch(configJson, "\"UseCustomScreenshotsPath\"\\s*:\\s*true"))
            {
                Match m = Regex.Match(configJson, "\"CustomScreenshotsPath\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"");
                string custom = m.Success ? Regex.Unescape(m.Groups[1].Value) : "";
                if (custom.Length > 0) return Environment.ExpandEnvironmentVariables(custom);
            }
            return Path.Combine(personal, "Screenshots");
        }

        public static string OutputFolder()
        {
            string personal = PersonalFolder(), json = null;
            try { string f = Path.Combine(personal, "ApplicationConfig.json"); if (File.Exists(f)) json = File.ReadAllText(f); } catch { }
            return FolderFrom(personal, json);
        }

        // ---- a recording in progress: ShareX records with ffmpeg, so while its ffmpeg runs, a recording is on. Polled (every 2 s)
        // only from the start of a recording until it ends
        public static bool Recording { get; private set; }
        public static event Action<bool> RecordingChanged; // UI thread: the Now Bar's red recording activity listens
        public static DateTime? RecordingSince; // UTC, when ffmpeg started (null when not recording)
        public static string LastRecording;     // the saved video's full path once found (about 1.5 s after the stop); null while recording. Never log it
        public static event Action RecordingSaved; // UI thread: LastRecording was just set
        static DateTime? ffStart;
        static DispatcherTimer poll;
        static DateTime armed;
        static bool seen;

        public static void Arm()
        {
            armed = DateTime.UtcNow; seen = false;
            if (poll == null)
            {
                poll = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
                poll.Tick += (s, e) => Step(Running());
            }
            poll.Start();
        }

        static bool Running()
        {
            ffStart = null;
            try
            {
                foreach (Process p in Process.GetProcessesByName("ffmpeg"))
                    using (p)
                    {
                        string path = Native.ProcessPath(p.Id);
                        if (path == null || path.IndexOf("ShareX", StringComparison.OrdinalIgnoreCase) < 0) continue;
                        try { DateTime t = p.StartTime.ToUniversalTime(); if (ffStart == null || t < ffStart) ffStart = t; } catch { }
                        if (ffStart == null) ffStart = DateTime.UtcNow;
                    }
            }
            catch { }
            return ffStart != null;
        }

        // One poll: ffmpeg seen -> recording; gone after that (or never seen within a minute and a half of the click) -> stop polling
        public static bool Next(bool wasRecording, bool ffmpeg, double secondsSinceArmed, out bool keepPolling)
        {
            keepPolling = ffmpeg || (wasRecording ? false : secondsSinceArmed < 90);
            return ffmpeg;
        }

        static void Step(bool ffmpeg)
        {
            bool keep, now = Next(Recording, ffmpeg, (DateTime.UtcNow - armed).TotalSeconds, out keep);
            if (!keep) poll.Stop();
            if (now == Recording) return;
            Recording = now;
            RecordingSince = now ? (ffStart ?? DateTime.UtcNow) : (DateTime?)null;
            if (now) LastRecording = null;
            if (RecordingChanged != null) RecordingChanged(now);
        }

        // Screenshot.OnRecordingEnded found the saved video
        internal static void Saved(string file)
        {
            LastRecording = file;
            if (RecordingSaved != null) RecordingSaved();
        }

        // ---- the capture: the toolbar is gone (a full screen or window grab must not show it) before ShareX starts
        public static void Capture(ShotMode m)
        {
            if (!Run(Args(m))) return;
            if (m == ShotMode.Record) Arm();
        }

        public static void StopRecording() { Run(StopArgs); }

        public static string Check()
        {
            var bad = new List<string>();
            if (Args(ShotMode.Area) != "-RectangleRegion" || Args(ShotMode.Window) != "-ActiveWindow" || Args(ShotMode.Screen) != "-PrintScreen"
                || Args(ShotMode.Record) != "-ScreenRecorder" || Args(ShotMode.Scrolling) != "-ScrollingCapture" || Args(ShotMode.Text) != "-OCR") bad.Add("actions");
            if (EditorArgs(@"C:\a b\x.png") != "-ImageEditor \"C:\\a b\\x.png\"" || UploadArgs("x\"y.png") != "\"xy.png\"") bad.Add("file args");
            if (FolderFrom(@"C:\P", null) != @"C:\P\Screenshots" || FolderFrom(@"C:\P", "{\"UseCustomScreenshotsPath\": false, \"CustomScreenshotsPath\": \"D:\\\\S\"}") != @"C:\P\Screenshots"
                || FolderFrom(@"C:\P", "{\"UseCustomScreenshotsPath\": true, \"CustomScreenshotsPath\": \"D:\\\\Shots\"}") != @"D:\Shots"
                || FolderFrom(@"C:\P", "{\"UseCustomScreenshotsPath\": true, \"CustomScreenshotsPath\": \"\"}") != @"C:\P\Screenshots") bad.Add("folder");
            bool keep;
            if (!Next(false, true, 3, out keep) || !keep || Next(true, false, 30, out keep) || keep || Next(false, false, 10, out keep) || !keep || Next(false, false, 100, out keep) || keep) bad.Add("recording polls");
            int saved = 0; Action on = () => saved++; RecordingSaved += on; Saved("v.mp4"); RecordingSaved -= on; string was = LastRecording; LastRecording = null;
            if (saved != 1 || was != "v.mp4") bad.Add("recording saved");
            if (InstallCommand != "winget install ShareX.ShareX") bad.Add("install command");
            if (UploadsEveryCapture("{\"AfterCaptureJob\": \"CopyImageToClipboard, SaveImageToFile\"}") || !UploadsEveryCapture("{\"AfterCaptureJob\": \"CopyImageToClipboard, UploadImageToHost\"}")
                || !UploadsEveryCapture(null) || !UploadsEveryCapture("{}")) bad.Add("upload guard");
            return bad.Count == 0 ? "PASS ShareX: command-line actions, file arguments, output folder, recording polls" : "FAIL ShareX: " + string.Join(", ", bad);
        }
    }
}
