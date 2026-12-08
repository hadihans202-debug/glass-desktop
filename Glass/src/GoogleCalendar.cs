// Adding events to Google Calendar from Glass (reading stays on the private iCal link, see Calendar.cs).
// Sign-in is OAuth for installed apps: the owner's own Cloud project (client id + secret), the browser consent page,
// and a one-off listener on 127.0.0.1 that catches Google's answer. Only the calendar.events scope is asked for.
// The secret and the refresh token are in Windows Credential Manager (Creds); the client id (not a secret) in glass-settings.
// Never logged: event titles, tokens, codes, the secret, or any URL with a query string.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

namespace Glass
{
    public static class GoogleCalendar
    {
        const string Scope = "https://www.googleapis.com/auth/calendar.events", TokenUrl = "https://oauth2.googleapis.com/token",
            EventsUrl = "https://www.googleapis.com/calendar/v3/calendars/primary/events", FormType = "application/x-www-form-urlencoded",
            ExpiredText = "Google sign-in expired: connect again";
        static readonly object gate = new object();
        static string access; static DateTime accessUntil; // the short-lived token, kept in memory only

        static GoogleCalendar() { ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072; } // TLS 1.2

        public static bool Ready { get { return HasKey && Open("gcal_refresh") != ""; } }

        class Oops : Exception { public Oops(string m) : base(m) { } } // a plain-English message for the user

        public static void Connect(string clientId, string clientSecret, Action<string> done)
        {
            clientId = (clientId ?? "").Trim(); clientSecret = (clientSecret ?? "").Trim();
            Run(done, () =>
            {
                if (clientId == "" || clientSecret == "") throw new Oops("Paste the client ID and secret first");
                string verifier = Random64(32), state = Random64(16);
                var probe = new TcpListener(IPAddress.Loopback, 0); // (a free port, chosen by Windows)
                probe.Start(); int port = ((IPEndPoint)probe.LocalEndpoint).Port; probe.Stop();
                string redirect = "http://127.0.0.1:" + port + "/";
                var listener = new HttpListener();
                listener.Prefixes.Add(redirect);
                listener.Start();
                try
                {
                    // The browser gets a short local link that forwards to Google: explorer.exe cuts a long argument at
                    // about 260 characters, which dropped the state and PKCE parts of the consent URL
                    string consent = ConsentUrl(clientId, redirect, Challenge(verifier), state);
                    Catalog.Open(redirect + "start");
                    DateTime until = DateTime.UtcNow.AddMinutes(3);
                    while (true)
                    {
                        var ar = listener.BeginGetContext(null, null);
                        int left = (int)(until - DateTime.UtcNow).TotalMilliseconds;
                        if (left <= 0 || !ar.AsyncWaitHandle.WaitOne(left)) throw new Oops("Google sign-in timed out: try again");
                        var ctx = listener.EndGetContext(ar);
                        if (ctx.Request.Url.AbsolutePath == "/start") { ctx.Response.Redirect(consent); ctx.Response.Close(); continue; }
                        var q = ctx.Request.QueryString;
                        string code = q["code"], error = q["error"];
                        if (code == null && error == null) { ctx.Response.StatusCode = 404; ctx.Response.Close(); continue; } // (favicon and such)
                        byte[] page = Encoding.UTF8.GetBytes("<!doctype html><meta charset=utf-8><title>Glass</title><body style=\"font:16px Segoe UI,sans-serif;margin:3em\">You can close this tab and go back to Glass.</body>");
                        ctx.Response.ContentType = "text/html; charset=utf-8";
                        ctx.Response.OutputStream.Write(page, 0, page.Length);
                        ctx.Response.Close();
                        if (q["state"] != state) throw new Oops("Google sign-in didn't match: try again");
                        if (error != null) throw new Oops(error == "access_denied" ? "Google sign-in was cancelled" : "Google sign-in failed (" + error + ")");
                        string reply;
                        int status = Send(TokenUrl, FormType, Form("code", code, "client_id", clientId, "client_secret", clientSecret,
                            "redirect_uri", redirect, "grant_type", "authorization_code", "code_verifier", verifier), null, out reply);
                        var j = Json(reply);
                        if (status != 200 || !j.ContainsKey("refresh_token")) throw new Oops("Google didn't accept the sign-in (" + status + " " + Str(j, "error") + "): check the client ID and secret");
                        if (!Creds.Set("gcal_client_secret", clientSecret) || !Creds.Set("gcal_refresh", Str(j, "refresh_token")))
                            throw new Oops("Windows didn't save the Google sign-in (Credential Manager): try again");
                        Settings.Set("gcal_client_secret", ""); Settings.Set("gcal_refresh", ""); // (an old sealed copy left there would be moved over these)
                        Settings.Set("gcal_client_id", clientId);
                        Keep(j);
                        return;
                    }
                }
                finally { listener.Close(); }
            });
        }

        // Again with the saved key (Google ends a "Testing" app's sign-in after about 7 days): no need to paste it again
        public static bool HasKey { get { return Settings.Get("gcal_client_id", "") != "" && Open("gcal_client_secret") != ""; } }
        public static void Connect(Action<string> done) { Connect(Settings.Get("gcal_client_id", ""), Open("gcal_client_secret"), done); }

        public static void Disconnect()
        {
            string refresh = Open("gcal_refresh");
            Expire();
            if (refresh == "") return;
            ThreadPool.QueueUserWorkItem(_ =>
            {
                try { string reply; Send("https://oauth2.googleapis.com/revoke", FormType, Form("token", refresh), null, out reply); }
                catch (Exception e) { Log.Write("Google Calendar revoke: " + e.Message); } // (best effort: it's forgotten here anyway)
            });
        }

        // allDay: start and end are the first and last day (inclusive); timed: local times
        public static void AddEvent(string title, DateTime start, DateTime end, bool allDay, Action<string> done)
        {
            string json = EventJson(title, start, end, allDay);
            Run(done, () =>
            {
                if (!allDay && end <= start) throw new Oops("The event ends before it starts");
                string reply;
                int status = Send(EventsUrl, "application/json; charset=utf-8", json, Token(), out reply);
                if (status == 401) { Expire(); throw new Oops(ExpiredText); }
                if (status == 403) throw new Oops("Google refused (403): is the Google Calendar API enabled in your Cloud project?");
                if (status != 200) throw new Oops("Google answered " + status + ": the event wasn't added");
            });
        }

        // ---------------------------------------------------------------- pieces

        static string ConsentUrl(string clientId, string redirect, string challenge, string state)
        {
            return "https://accounts.google.com/o/oauth2/v2/auth?" + Form("client_id", clientId, "redirect_uri", redirect, "response_type", "code",
                "scope", Scope, "code_challenge", challenge, "code_challenge_method", "S256", "state", state,
                "access_type", "offline", "prompt", "consent"); // (offline + consent: Google always hands back a refresh token)
        }

        // shortcut: no IANA timeZone (no Windows->IANA map on .NET 4), the offset alone fixes the instant; add one if recurring events come
        static string EventJson(string title, DateTime start, DateTime end, bool allDay)
        {
            Func<DateTime, object> when = t => allDay
                ? (object)new Dictionary<string, object> { { "date", t.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture) } }
                : new Dictionary<string, object> { { "dateTime", new DateTimeOffset(t).ToString("yyyy-MM-dd'T'HH:mm:sszzz", CultureInfo.InvariantCulture) } };
            if (allDay) { start = start.Date; end = (end.Date < start ? start : end.Date).AddDays(1); } // Google's all-day end is exclusive
            return new JavaScriptSerializer().Serialize(new Dictionary<string, object> { { "summary", title ?? "" }, { "start", when(start) }, { "end", when(end) } });
        }

        // A valid access token: the cached one, or a fresh one from the refresh token
        static string Token()
        {
            lock (gate) if (access != null && DateTime.UtcNow < accessUntil) return access;
            string refresh = Open("gcal_refresh");
            if (refresh == "") throw new Oops("Connect Google Calendar first");
            string reply;
            int status = Send(TokenUrl, FormType, Form("client_id", Settings.Get("gcal_client_id", ""), "client_secret", Open("gcal_client_secret"),
                "refresh_token", refresh, "grant_type", "refresh_token"), null, out reply);
            var j = Json(reply);
            if (status == 200 && j.ContainsKey("access_token")) return Keep(j);
            if (status == 401 || Str(j, "error") == "invalid_grant") { Expire(); throw new Oops(ExpiredText); }
            throw new Oops("Google answered " + status + " to the sign-in refresh");
        }

        static string Keep(Dictionary<string, object> j)
        {
            int secs; int.TryParse(Str(j, "expires_in"), out secs);
            lock (gate) { access = Str(j, "access_token"); accessUntil = DateTime.UtcNow.AddSeconds(Math.Max(0, secs - 60)); return access; }
        }

        static void Expire() { Creds.Set("gcal_refresh", null); Settings.Set("gcal_refresh", ""); lock (gate) access = null; }

        // The work runs off the UI thread; done always comes back on it
        static void Run(Action<string> done, Action work)
        {
            ThreadPool.QueueUserWorkItem(_ =>
            {
                string error = null;
                try { work(); }
                catch (Oops e) { error = e.Message; }
                catch (WebException e) { error = "Can't reach Google: check the connection"; Log.Write("Google Calendar: " + e.Status); }
                catch (Exception e) { error = "Google Calendar hit an error (see glass-errors.log)"; Log.Write(e); }
                App.Wpf.Dispatcher.BeginInvoke(new Action(() => { try { if (done != null) done(error); } catch (Exception e) { Log.Write(e); } }));
            });
        }

        // POST; an HTTP error still returns its status and body
        static int Send(string url, string type, string body, string bearer, out string reply)
        {
            var req = (HttpWebRequest)WebRequest.Create(url);
            req.Method = "POST"; req.ContentType = type; req.UserAgent = "Glass desktop";
            req.Timeout = req.ReadWriteTimeout = 20000;
            if (bearer != null) req.Headers[HttpRequestHeader.Authorization] = "Bearer " + bearer;
            byte[] data = Encoding.UTF8.GetBytes(body);
            using (var s = req.GetRequestStream()) s.Write(data, 0, data.Length);
            HttpWebResponse res;
            try { res = (HttpWebResponse)req.GetResponse(); }
            catch (WebException e) { res = e.Response as HttpWebResponse; if (res == null) throw; }
            using (res) using (var r = new StreamReader(res.GetResponseStream(), Encoding.UTF8)) { reply = r.ReadToEnd(); return (int)res.StatusCode; }
        }

        static string Form(params string[] kv)
        {
            var sb = new StringBuilder();
            for (int i = 0; i + 1 < kv.Length; i += 2) sb.Append(i == 0 ? "" : "&").Append(Uri.EscapeDataString(kv[i])).Append('=').Append(Uri.EscapeDataString(kv[i + 1] ?? ""));
            return sb.ToString();
        }

        static Dictionary<string, object> Json(string s)
        {
            try { return new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(s) ?? new Dictionary<string, object>(); }
            catch (Exception) { return new Dictionary<string, object>(); }
        }
        static string Str(Dictionary<string, object> j, string key) { object v; return j.TryGetValue(key, out v) && v != null ? Convert.ToString(v, CultureInfo.InvariantCulture) : ""; }

        static string B64Url(byte[] b) { return Convert.ToBase64String(b).TrimEnd('=').Replace('+', '-').Replace('/', '_'); }
        static string Random64(int bytes) { var b = new byte[bytes]; using (var r = RandomNumberGenerator.Create()) r.GetBytes(b); return B64Url(b); }
        static string Challenge(string verifier) { using (var h = SHA256.Create()) return B64Url(h.ComputeHash(Encoding.ASCII.GetBytes(verifier))); }

        // ---------------------------------------------------------------- DPAPI (current user)

        [StructLayout(LayoutKind.Sequential)] struct Blob { public int Size; public IntPtr Data; }
        [DllImport("crypt32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool CryptProtectData(ref Blob input, string desc, IntPtr entropy, IntPtr reserved, IntPtr prompt, int flags, ref Blob output);
        [DllImport("crypt32.dll", SetLastError = true)]
        static extern bool CryptUnprotectData(ref Blob input, IntPtr desc, IntPtr entropy, IntPtr reserved, IntPtr prompt, int flags, ref Blob output);
        [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr h);

        static byte[] Dpapi(byte[] data, bool protect)
        {
            var input = new Blob { Size = data.Length, Data = Marshal.AllocHGlobal(Math.Max(1, data.Length)) };
            var output = new Blob();
            try
            {
                Marshal.Copy(data, 0, input.Data, data.Length);
                bool ok = protect ? CryptProtectData(ref input, null, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, 1, ref output) // 1: never show UI
                                  : CryptUnprotectData(ref input, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, 1, ref output);
                if (!ok) throw new Win32Exception(Marshal.GetLastWin32Error());
                var r = new byte[output.Size];
                Marshal.Copy(output.Data, r, 0, output.Size);
                return r;
            }
            finally { Marshal.FreeHGlobal(input.Data); if (output.Data != IntPtr.Zero) LocalFree(output.Data); }
        }
        static string Seal(string s) { return Convert.ToBase64String(Dpapi(Encoding.UTF8.GetBytes(s), true)); }
        static string Unseal(string b64) { return Encoding.UTF8.GetString(Dpapi(Convert.FromBase64String(b64), false)); }
        // A secret from Credential Manager. An older Glass kept it DPAPI-sealed in glass-settings: moved over on first read
        static string Open(string key)
        {
            string old = Settings.Get(key, "");
            if (old == "") return Creds.Get(key);
            string s;
            try { s = Unseal(old); }
            catch (Exception e) { Log.Write("Google Calendar: a stored key can't be read (" + e.Message + ")"); s = ""; } // (another user or PC)
            if (s == "" || Creds.Set(key, s)) Settings.Set(key, "");
            return s != "" ? s : Creds.Get(key);
        }

        // ---------------------------------------------------------------- self-check (offline)

        public static string Check()
        {
            try
            {
                var fails = new List<string>();
                if (Challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk") != "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM") fails.Add("PKCE challenge"); // (RFC 7636, appendix B)
                if (Random64(32).Length != 43) fails.Add("verifier length");
                string timed = EventJson("Tea \"&\" talk", new DateTime(2026, 3, 1, 9, 30, 0), new DateTime(2026, 3, 1, 10, 0, 0), false);
                string off = new DateTimeOffset(new DateTime(2026, 3, 1, 9, 30, 0)).ToString("zzz", CultureInfo.InvariantCulture);
                var t = Json(timed);
                var ts = t.ContainsKey("start") ? t["start"] as Dictionary<string, object> : null;
                if (Str(t, "summary") != "Tea \"&\" talk" || ts == null || Str(ts, "dateTime") != "2026-03-01T09:30:00" + off) fails.Add("timed JSON " + timed);
                string allDay = EventJson("Trip", new DateTime(2026, 12, 31, 15, 0, 0), new DateTime(2026, 12, 31), true);
                if (allDay != "{\"summary\":\"Trip\",\"start\":{\"date\":\"2026-12-31\"},\"end\":{\"date\":\"2027-01-01\"}}") fails.Add("all-day JSON " + allDay);
                string url = ConsentUrl("id.apps.googleusercontent.com", "http://127.0.0.1:5123/", "CH", "ST");
                foreach (string part in new[] { "scope=" + Uri.EscapeDataString(Scope), "code_challenge=CH", "code_challenge_method=S256", "state=ST",
                                                "redirect_uri=http%3A%2F%2F127.0.0.1%3A5123%2F", "response_type=code", "access_type=offline" })
                    if (url.IndexOf(part, StringComparison.Ordinal) < 0) fails.Add("consent URL lacks " + part);
                if (Unseal(Seal("s3cret é")) != "s3cret é") fails.Add("DPAPI round trip"); // (still reads what an older Glass sealed)
                if (!Creds.Check().StartsWith("PASS")) fails.Add("Credential Manager round trip");
                if (Form("a b", "x&y=z") != "a%20b=x%26y%3Dz") fails.Add("form encoding");
                return fails.Count == 0 ? "PASS google calendar: PKCE, event JSON, consent URL, DPAPI, form encoding"
                                        : "FAIL google calendar: " + string.Join("; ", fails);
            }
            catch (Exception e) { return "FAIL google calendar: " + e.Message; }
        }
    }
}
