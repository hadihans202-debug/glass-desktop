// One web GET for the widgets: TLS 1.2, a timeout (WebClient has none and can wait 100 s), UTF-8.
// Errors (offline, slow, 404) are thrown as WebException so each caller handles them its own way.
using System.IO;
using System.Net;
using System.Text;

namespace Glass
{
    public static class Http
    {
        public static WebResponse Open(string url, int timeoutMs, string userAgent = "Glass desktop", bool compressed = false)
        {
            ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072; // TLS 1.2
            var req = (HttpWebRequest)WebRequest.Create(url);
            req.Timeout = req.ReadWriteTimeout = timeoutMs;
            req.UserAgent = userAgent;
            // (only where the server is known to send it right: asked of the weather server, its reply broke .NET's reader)
            if (compressed) req.AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate;
            return req.GetResponse();
        }

        public static string Get(string url, int timeoutMs, string userAgent = "Glass desktop", bool compressed = false)
        {
            using (var res = Open(url, timeoutMs, userAgent, compressed)) using (var r = new StreamReader(res.GetResponseStream(), Encoding.UTF8)) return r.ReadToEnd();
        }
    }
}
