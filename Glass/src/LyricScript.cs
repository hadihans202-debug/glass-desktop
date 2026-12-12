// The owner's own lyrics script (Settings > Live Activities > Your own lyrics), one of the lyric sources ("script").
// It runs as the signed-in user, never as admin (Glass is admin: Explorer's token is used, through Windows' secondary logon
// service; if that fails it doesn't run at all), in its own folder, with no window, for at most 8 s: then it and anything it
// started are killed (a job object).
//   Environment: GLASS_ARTIST, GLASS_TITLE, GLASS_DURATION (seconds), GLASS_ALBUM ("" when none).
//   Arguments (.exe and .py only): artist, title, duration, album, in that order. .ps1 / .bat / .cmd get the environment only:
//   their shells would read characters in a title (& | < > - $) as commands or switches. For .bat / .cmd the four values also
//   lose " & | < > ^ % ! and control characters (cmd expands %GLASS_TITLE% before it reads them: a web page sets the title);
//   use setlocal EnableDelayedExpansion and !GLASS_TITLE! there. A .bat runs after chcp 65001 (UTF-8 out).
//   Output (stdout, UTF-8; the console code page is also read): LRC, plain text, or LRCLIB-style JSON. Exit code 0 = found,
//   anything else = none. Nothing about the song, the script or its output is logged.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace Glass
{
    static class LyricScript
    {
        public static string Path() { return Settings.Get("lyrics_script", "").Trim(); }

        // The script's stdout when it exits 0 in time; null when it exits non-zero (none); throws when it can't be run,
        // and TimeoutException when it ran too long (killed)
        public static string Run(string script, string artist, string title, int secs, string album, int timeoutMs = 8000)
        {
            if (string.IsNullOrEmpty(script) || !File.Exists(script)) throw new FileNotFoundException("your lyrics script isn't there");
            string[] song = { artist ?? "", title ?? "", secs.ToString(CultureInfo.InvariantCulture), album ?? "" };
            string sys = Environment.SystemDirectory, args = " " + string.Join(" ", song.Select(Quote)), cmd, ext = System.IO.Path.GetExtension(script).ToLowerInvariant();
            if (ext == ".bat" || ext == ".cmd") song = song.Select(ForCmd).ToArray();
            switch (ext)
            {
                case ".exe": cmd = Quote(script) + args; break;
                case ".py":
                    string py = OnPath("py.exe") ?? OnPath("python.exe");
                    if (py == null) throw new FileNotFoundException("Python isn't installed (py.exe or python.exe on PATH)");
                    cmd = Quote(py) + " " + Quote(script) + args;
                    break;
                case ".ps1": cmd = Quote(System.IO.Path.Combine(sys, @"WindowsPowerShell\v1.0\powershell.exe")) + " -NoProfile -NonInteractive -ExecutionPolicy Bypass -File " + Quote(script); break;
                // (/s: cmd drops the outer quotes and keeps the script's own, always there; a path can't hold a quote)
                case ".bat": case ".cmd": cmd = Quote(System.IO.Path.Combine(sys, "cmd.exe")) + " /d /s /c \"chcp 65001 >nul & \"" + script + "\"\""; break;
                default: throw new InvalidDataException("your lyrics script must be an .exe, .ps1, .py, .bat or .cmd");
            }
            var env = new Dictionary<string, string> { { "GLASS_ARTIST", song[0] }, { "GLASS_TITLE", song[1] }, { "GLASS_DURATION", song[2] }, { "GLASS_ALBUM", song[3] },
                                                       { "PYTHONIOENCODING", "utf-8" }, { "PYTHONUTF8", "1" } };
            int code;
            byte[] output = Start(cmd, System.IO.Path.GetDirectoryName(script), env, timeoutMs, out code);
            return code == 0 ? Decode(output) : null;
        }

        // A song value safe for cmd's %VAR% expansion: no quote, operator, escape, % or ! (delayed expansion) and no control characters
        internal static string ForCmd(string v) { return System.Text.RegularExpressions.Regex.Replace(v ?? "", "[\"&|<>^%!\\x00-\\x1f]", ""); }

        // Can't run now (Explorer restarting): no day off, asked again next song
        internal class NotNow : Exception { public NotNow(string m) : base(m) { } }

        // UTF-8, else (a PowerShell or cmd script writing in the console's code page) the OEM code page
        static string Decode(byte[] b)
        {
            try { return new UTF8Encoding(false, true).GetString(b).TrimStart('\uFEFF'); }
            catch (DecoderFallbackException) { return Encoding.GetEncoding(CultureInfo.CurrentCulture.TextInfo.OEMCodePage).GetString(b); }
        }

        static string OnPath(string exe)
        {
            foreach (string d in (Environment.GetEnvironmentVariable("PATH") ?? "").Split(';'))
            {
                if (d.Trim().Length == 0 || d.IndexOf("WindowsApps", StringComparison.OrdinalIgnoreCase) >= 0) continue; // (the Store's "python" opens the Store)
                try { string f = System.IO.Path.Combine(d.Trim().Trim('"'), exe); if (File.Exists(f)) return f; } catch (ArgumentException) { }
            }
            return null;
        }

        // One argument as Windows programs split a command line (CommandLineToArgvW / the C runtime): quotes and the backslashes before them
        internal static string Quote(string a)
        {
            if (a.Length > 0 && a.IndexOfAny(new[] { ' ', '\t', '\n', '\v', '"' }) < 0) return a;
            var sb = new StringBuilder("\"");
            for (int i = 0; ; i++)
            {
                int slashes = 0;
                while (i < a.Length && a[i] == '\\') { slashes++; i++; }
                if (i == a.Length) { sb.Append('\\', slashes * 2); break; }
                if (a[i] == '"') sb.Append('\\', slashes * 2 + 1).Append('"');
                else sb.Append('\\', slashes).Append(a[i]);
            }
            return sb.Append('"').ToString();
        }

        // ---- starting it as the user, with its stdout in a pipe

        static bool Elevated()
        {
            using (var id = System.Security.Principal.WindowsIdentity.GetCurrent())
                return new System.Security.Principal.WindowsPrincipal(id).IsInRole(System.Security.Principal.WindowsBuiltInRole.Administrator);
        }

        static byte[] Start(string cmd, string dir, Dictionary<string, string> extra, int timeoutMs, out int code)
        {
            IntPtr token = IntPtr.Zero, envBlock = IntPtr.Zero, read = IntPtr.Zero, write = IntPtr.Zero, nul = IntPtr.Zero, job = IntPtr.Zero;
            var pi = new PROCESS_INFORMATION();
            try
            {
                bool admin = Elevated();
                if (admin) token = UserToken(); // (throws: never run as admin)
                var vars = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                if (token != IntPtr.Zero)
                {
                    IntPtr b;
                    if (!CreateEnvironmentBlock(out b, token, false)) throw Fail("the user's environment");
                    try { for (IntPtr p = b; ; ) { string s = Marshal.PtrToStringUni(p); if (string.IsNullOrEmpty(s)) break; Add(vars, s); p = new IntPtr(p.ToInt64() + (s.Length + 1) * 2); } }
                    finally { DestroyEnvironmentBlock(b); }
                }
                else foreach (System.Collections.DictionaryEntry e in Environment.GetEnvironmentVariables()) vars[(string)e.Key] = (string)e.Value;
                foreach (var kv in extra) vars[kv.Key] = kv.Value.Replace("\0", "");
                envBlock = Marshal.StringToHGlobalUni(string.Concat(vars.Select(kv => kv.Key + "=" + kv.Value + "\0")) + "\0");

                var sa = new SECURITY_ATTRIBUTES { nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES)), bInheritHandle = true };
                if (!CreatePipe(out read, out write, ref sa, 0)) throw Fail("a pipe");
                SetHandleInformation(read, 1, 0); // (only the write end goes to the script)
                nul = CreateFileW("NUL", 0x40000000 | 0x80000000, 3, ref sa, 3, 0, IntPtr.Zero); // stdin / stderr: nothing
                var si = new STARTUPINFO { cb = Marshal.SizeOf(typeof(STARTUPINFO)), dwFlags = 0x100 | 0x1, wShowWindow = 0, hStdInput = nul, hStdOutput = write, hStdError = nul };
                const int Suspended = 0x4, Unicode = 0x400, NoWindow = 0x08000000;
                bool ok = token != IntPtr.Zero
                    ? CreateProcessWithTokenW(token, 0, null, new StringBuilder(cmd), Suspended | Unicode | NoWindow, envBlock, dir, ref si, out pi)
                    : CreateProcessW(null, new StringBuilder(cmd), IntPtr.Zero, IntPtr.Zero, true, Suspended | Unicode | NoWindow, envBlock, dir, ref si, out pi);
                if (!ok) throw Fail("starting it");
                job = CreateJobObjectW(IntPtr.Zero, null);
                if (job == IntPtr.Zero || !AssignProcessToJobObject(job, pi.hProcess)) // (whatever it starts is in the job too: killed with it)
                {
                    Exception f = Fail("a job object"); // (read before TerminateProcess changes the last error)
                    TerminateProcess(pi.hProcess, 1); // (still suspended: never ran a line)
                    throw f;
                }
                ResumeThread(pi.hThread);
                CloseHandle(write); write = IntPtr.Zero; // (ours closed: the pipe ends when the script's side does)

                var buffer = new MemoryStream();
                IntPtr pipe = read;
                read = IntPtr.Zero; // (the reader's stream owns it now)
                var reader = new Thread(() =>
                {
                    try
                    {
                        using (var s = new FileStream(new Microsoft.Win32.SafeHandles.SafeFileHandle(pipe, true), FileAccess.Read, 4096))
                        {
                            var chunk = new byte[8192];
                            for (int n; (n = s.Read(chunk, 0, chunk.Length)) > 0; ) lock (buffer) if (buffer.Length < (4 << 20)) buffer.Write(chunk, 0, n);
                        }
                    }
                    catch (IOException) { }
                }) { IsBackground = true };
                reader.Start();
                bool exited = WaitForSingleObject(pi.hProcess, timeoutMs) == 0;
                if (!exited)
                {
                    TerminateJobObject(job, 1);
                    TerminateProcess(pi.hProcess, 1);
                    throw new TimeoutException("your lyrics script took longer than " + timeoutMs / 1000.0 + " s (stopped)");
                }
                if (!GetExitCodeProcess(pi.hProcess, out code)) code = 1;
                TerminateJobObject(job, 0); // (anything it left running, which would hold the pipe open)
                reader.Join(1500);
                lock (buffer) return buffer.ToArray();
            }
            finally
            {
                foreach (IntPtr h in new[] { token, write, nul, job, pi.hProcess, pi.hThread, read }) if (h != IntPtr.Zero && h != new IntPtr(-1)) CloseHandle(h);
                if (envBlock != IntPtr.Zero) Marshal.FreeHGlobal(envBlock);
            }
        }

        static void Add(IDictionary<string, string> vars, string entry)
        {
            int eq = entry.IndexOf('=', 1); // (names like "=C:" start with '=')
            if (eq > 0) vars[entry.Substring(0, eq)] = entry.Substring(eq + 1);
        }

        // The signed-in user's own (not elevated) token, from Explorer's process, as a primary token
        static IntPtr UserToken()
        {
            int pid;
            GetWindowThreadProcessId(GetShellWindow(), out pid);
            if (pid == 0) throw new NotNow("Explorer isn't running, so your lyrics script can't run as you (tried again next song)");
            IntPtr proc = OpenProcess(0x1000, false, pid), token = IntPtr.Zero, dup; // PROCESS_QUERY_LIMITED_INFORMATION
            if (proc == IntPtr.Zero) throw Fail("Explorer");
            try
            {
                if (!OpenProcessToken(proc, 0x1 | 0x2 | 0x8 | 0x80 | 0x100, out token)) throw Fail("Explorer's sign-in"); // assign primary, duplicate, query, adjust default / session
                int elevated, len;
                if (!GetTokenInformation(token, 20, out elevated, 4, out len)) throw Fail("Explorer's sign-in"); // TokenElevation
                if (elevated != 0) throw new InvalidOperationException("your lyrics script won't run: with UAC off Windows runs everything as admin, and it never runs as admin");
                if (!DuplicateTokenEx(token, 0x02000000, IntPtr.Zero, 2, 1, out dup)) throw Fail("Explorer's sign-in"); // all it allows; impersonation level; primary
                return dup;
            }
            finally { if (token != IntPtr.Zero) CloseHandle(token); CloseHandle(proc); }
        }

        static Exception Fail(string what) { return new InvalidOperationException("your lyrics script couldn't run (" + what + ": error " + Marshal.GetLastWin32Error() + ")"); }

        // Self-check (Settings' --shot list): quoting round-trips through Windows' own splitter; a script runs as the user with the
        // song in its environment, a non-zero exit is "none", and one that runs too long is stopped (with what it started)
        public static string Check()
        {
            var bad = new List<string>();
            foreach (string a in new[] { "plain", "two words", "", "quote\"inside", @"C:\dir with space\", "back\\\\\"slash", "-x", "A & B | C" })
            {
                int n;
                IntPtr argv = CommandLineToArgvW("x.exe " + Quote(a), out n);
                string back = n == 2 ? Marshal.PtrToStringUni(Marshal.ReadIntPtr(argv, IntPtr.Size)) : null;
                LocalFree(argv);
                if (back != a) bad.Add("quoting");
            }
            string dir = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "glass-lyric-script-" + Guid.NewGuid().ToString("N"));
            try
            {
                Directory.CreateDirectory(dir);
                string ok = System.IO.Path.Combine(dir, "lyrics.cmd"), slow = System.IO.Path.Combine(dir, "slow.cmd");
                File.WriteAllText(ok, "@echo off\r\nsetlocal EnableDelayedExpansion\r\nif \"!GLASS_DURATION!\"==\"1\" exit /b 3\r\nwhoami /groups | findstr /c:\"S-1-16-12288\" >nul\r\n" +
                                      "if !errorlevel!==0 (echo [00:01.00] admin) else (echo [00:01.00] user)\r\necho [00:02.00] !GLASS_ARTIST!\r\n");
                // slow: it also starts a child that would leave a file 3 s later: killed with it (the job)
                File.WriteAllText(slow, "@echo off\r\nstart \"\" /b cmd /d /c \"ping -n 4 127.0.0.1 >nul & echo x> alive.txt\"\r\nping -n 30 127.0.0.1 >nul\r\necho [00:01.00] late\r\n");
                // a title a web page set, against the careless %GLASS_TITLE% (and the sample's !GLASS_TITLE!)
                string naive = System.IO.Path.Combine(dir, "naive.bat"), careful = System.IO.Path.Combine(dir, "careful.cmd");
                File.WriteAllText(naive, "@echo off\r\necho [00:01.00] %GLASS_TITLE%\r\n");
                File.WriteAllText(careful, "@echo off\r\nsetlocal EnableDelayedExpansion\r\necho [00:01.00] !GLASS_TITLE!\r\n");
                foreach (string f in new[] { naive, careful })
                    foreach (string t in new[] { "x\" & echo PWNED", "x & echo PWNED", "x | echo PWNED", "x%PATH%!PATH!^& echo PWNED", "x\r\necho PWNED" })
                    {
                        string o0 = Run(f, "a", t, 30, null) ?? "";
                        if (o0.Split('\n').Any(ln => ln.Trim() == "PWNED") || o0.Contains("\\") || !o0.Contains("x")) bad.Add("cmd injection");
                    }
                List<Lyrics.Line> l = Lyrics.Parse(Run(ok, "Tester", "T", 200, null));
                if (l == null || l.Count != 2 || l[1].Text != "Tester") bad.Add("run");
                else if (l[0].Text != "user") bad.Add("ran as admin");
                if (Run(ok, "Tester", "T", 1, null) != null) bad.Add("non-zero exit");
                // a script's LRC with [offset:+1000] (a second sooner): the right line at a few moments, also after seeking back
                string off = System.IO.Path.Combine(dir, "offset.cmd");
                File.WriteAllText(off, "@echo off\r\necho [offset:+1000]\r\necho [00:05.00] one\r\necho [00:10.00] two\r\necho [00:20.00] three\r\n");
                LyricSources.Hit h = LyricSources.Own(Run(off, "a", "b", 30, null));
                List<Lyrics.Line> o = h == null ? null : Lyrics.Parse(h.Lrc);
                Func<double, int> at = secs => Lyrics.At(o, TimeSpan.FromSeconds(secs));
                if (o == null || o.Count != 3 || at(3.9) != -1 || at(4.5) != 0 || at(9.5) != 1 || at(25) != 2 || at(4.2) != 0 || at(19.2) != 2) bad.Add("script LRC timing");
                var sw = System.Diagnostics.Stopwatch.StartNew();
                bool stopped = false;
                try { Run(slow, "a", "b", 1, null, 800); } catch (TimeoutException) { stopped = true; }
                if (!stopped || sw.ElapsedMilliseconds > 3000) bad.Add("timeout");
                Thread.Sleep(4500);
                if (File.Exists(System.IO.Path.Combine(dir, "alive.txt"))) bad.Add("child left running");
            }
            catch (Exception e) { bad.Add("error " + e.GetType().Name); }
            finally { try { Directory.Delete(dir, true); } catch { } }
            return (bad.Count == 0 ? "PASS" : "FAIL") + " lyrics script (quoting, runs as you with the song in its environment, no cmd injection, exit code, 8 s limit kills its children)" + (bad.Count == 0 ? "" : ": " + string.Join(", ", bad.Distinct()));
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct STARTUPINFO
        {
            public int cb; public string lpReserved, lpDesktop, lpTitle;
            public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
            public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
        }
        struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }
        struct SECURITY_ATTRIBUTES { public int nLength; public IntPtr lpSecurityDescriptor; public bool bInheritHandle; }

        [DllImport("kernel32.dll", SetLastError = true)] static extern bool CreatePipe(out IntPtr read, out IntPtr write, ref SECURITY_ATTRIBUTES sa, int size);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetHandleInformation(IntPtr h, int mask, int flags);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern IntPtr CreateFileW(string name, uint access, int share, ref SECURITY_ATTRIBUTES sa, int disposition, int flags, IntPtr template);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessW(string app, StringBuilder cmd, IntPtr pa, IntPtr ta, bool inherit, int flags, IntPtr env, string dir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
        [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessWithTokenW(IntPtr token, int logonFlags, string app, StringBuilder cmd, int flags, IntPtr env, string dir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
        [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(IntPtr process, int access, out IntPtr token);
        [DllImport("advapi32.dll", SetLastError = true)] static extern bool GetTokenInformation(IntPtr token, int cls, out int value, int size, out int len);
        [DllImport("advapi32.dll", SetLastError = true)] static extern bool DuplicateTokenEx(IntPtr token, int access, IntPtr sa, int level, int type, out IntPtr dup);
        [DllImport("userenv.dll", SetLastError = true)] static extern bool CreateEnvironmentBlock(out IntPtr env, IntPtr token, bool inherit);
        [DllImport("userenv.dll")] static extern bool DestroyEnvironmentBlock(IntPtr env);
        [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(int access, bool inherit, int pid);
        [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
        [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr hwnd, out int pid);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern IntPtr CreateJobObjectW(IntPtr sa, string name);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool TerminateJobObject(IntPtr job, int code);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool TerminateProcess(IntPtr process, int code);
        [DllImport("kernel32.dll")] static extern int ResumeThread(IntPtr thread);
        [DllImport("kernel32.dll")] static extern int WaitForSingleObject(IntPtr h, int ms);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetExitCodeProcess(IntPtr process, out int code);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CommandLineToArgvW(string cmd, out int count);
        [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr p);
    }
}
