using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

// A research source for models without hosted search. Queries contain only fixed public topics.
static class AiWebSearch
{
    public const string KeyTarget = "ModePicker Brave Search";
    const string Endpoint = "https://api.search.brave.com/res/v1/web/search";
    const int Limit = 4, MaxResponseChars = 131072;
    static readonly string[] Topics =
    {
        "G-Helper GPU modes Optimized Standard Eco Zephyrus GA403UI external display",
        "ASUS Zephyrus GA403UI Windows battery usage G-Helper GPU power battery troubleshooting",
        "site:github.com/seerge/g-helper G-Helper performance modes automatic power source switch",
        "site:github.com/seerge/g-helper ASUS G14 GA403UI G-Helper power profiles",
        "ASUS GA403UI temperature fan behavior G-Helper Ryzen 8945HS thermal power limits",
        "ASUS GA403UI Windows 11 Wi-Fi driver reconnect support",
        "Windows 11 game frame pacing graphics optimizations fullscreen ASUS GA403UI",
        "ASUS GA403UI drivers BIOS G-Helper official releases",
        "site:github.com/seerge/g-helper G-Helper Zephyrus GA403UI settings documentation",
        "site:github.com/seerge/g-helper GA403UI 8945HS G-Helper CPU limits clock undervolt",
        "site:github.com/seerge/g-helper GA403UI G-Helper CPU GPU fan curves custom",
        "Microsoft Windows 11 Modern Standby sleep study ASUS GA403UI hibernate"
    };

    public static string Try(int action, out List<string[]> sources)
    {
        sources = new List<string[]>();
        if (State.ReadOnly || action < 0 || action >= Topics.Length) return null;
        string key = Gemini.ReadKey(KeyTarget);
        if (string.IsNullOrWhiteSpace(key)) return null;
        try
        {
            ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072;
            var request = (HttpWebRequest)WebRequest.Create(Endpoint + "?count=4&text_decorations=false&result_filter=web&q=" + Uri.EscapeDataString(Topics[action]));
            request.AllowAutoRedirect = false;
            request.Timeout = request.ReadWriteTimeout = 5000;
            request.Accept = "application/json";
            request.Headers["X-Subscription-Token"] = key;
            using (var response = (HttpWebResponse)request.GetResponse())
            using (var reader = new StreamReader(response.GetResponseStream()))
            {
                if (response.StatusCode != HttpStatusCode.OK) return null;
                var buffer = new char[MaxResponseChars + 1];
                int count = reader.ReadBlock(buffer, 0, buffer.Length);
                if (count > MaxResponseChars) return null;
                return Parse(new string(buffer, 0, count), out sources);
            }
        }
        catch (WebException ex) { if (ex.Response != null) ex.Response.Close(); }
        catch (IOException) { }
        catch (InvalidOperationException) { }
        catch (ArgumentException) { }
        return null;
    }

    static object Field(object item, string name)
    {
        var map = item as Dictionary<string, object>;
        object value;
        return map != null && map.TryGetValue(name, out value) ? value : null;
    }

    static string Plain(string s, int limit)
    {
        if (string.IsNullOrEmpty(s)) return "";
        s = s.Substring(0, Math.Min(4096, s.Length));
        s = Regex.Replace(WebUtility.HtmlDecode(Regex.Replace(s, "<[^<>]*>", "")), @"\s+", " ").Trim();
        return s.Substring(0, Math.Min(limit, s.Length));
    }

    static string Parse(string json, out List<string[]> sources)
    {
        sources = new List<string[]>();
        var results = Field(Field(Json.Parse(json), "web"), "results") as List<object>;
        if (results == null) return null;
        var evidence = new List<object>();
        foreach (object result in results.Take(Limit * 2))
        {
            string url = Field(result, "url") as string;
            Uri uri;
            if (!Uri.TryCreate(url, UriKind.Absolute, out uri) || uri.Scheme != Uri.UriSchemeHttps || uri.UserInfo.Length > 0 || uri.IsLoopback ||
                url.Length > 1000 || Regex.IsMatch(url, @"[\s""'<>\\]") || sources.Any(s => s[0] == url)) continue;
            string title = Plain(Field(result, "title") as string, 160);
            string snippet = Plain(Field(result, "description") as string, 500);
            if (snippet.Length == 0) continue;
            if (title.Length == 0) title = uri.Host;
            sources.Add(new[] { url, title });
            evidence.Add(new { title, url, snippet });
            if (evidence.Count == Limit) break;
        }
        return evidence.Count == 0 ? null : new JavaScriptSerializer().Serialize(evidence);
    }

    internal static string Check()
    {
        List<string[]> sources;
        string text = Parse(@"{""web"":{""results"":[
            {""url"":""https://rog.asus.com/laptops/"",""title"":""ASUS <b>Support</b>"",""description"":""Release notes &amp; updates""},
            {""url"":""https://rog.asus.com/laptops/"",""title"":""duplicate"",""description"":""duplicate""},
            {""url"":""https://account@rog.asus.com/"",""description"":""not a link to display""},
            {""url"":""file:///private.txt"",""description"":""local path""}
        ]}}", out sources);
        bool ok = text != null && sources.Count == 1 && sources[0][1] == "ASUS Support" &&
            text.Contains("Release notes") && !text.Contains("duplicate") && !text.Contains("private") &&
            Parse("{}", out sources) == null && sources.Count == 0;
        return (ok ? "PASS" : "FAIL") + " independent search: fixed public topics, safe citations and bounded snippets";
    }
}
