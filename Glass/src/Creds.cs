// Secrets (calendar links, the Google sign-in) in Windows Credential Manager, for this Windows user only: never in
// glass-settings.txt or the log. Each is a generic credential named "Glass/<name>", its value stored as UTF-8.
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace Glass
{
    public static class Creds
    {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct Credential
        {
            public int Flags, Type; public string TargetName, Comment; public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
            public int BlobSize; public IntPtr Blob; public int Persist, AttributeCount; public IntPtr Attributes; public string TargetAlias, UserName;
        }
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredReadW(string target, int type, int flags, out IntPtr cred);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredWriteW(ref Credential cred, int flags);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredDeleteW(string target, int type, int flags);
        [DllImport("advapi32.dll")] static extern void CredFree(IntPtr p);
        const int Generic = 1, LocalMachine = 2, NotFound = 1168;

        // "" when there's none (or it can't be read)
        public static string Get(string name)
        {
            IntPtr p;
            if (!CredReadW("Glass/" + name, Generic, 0, out p)) return "";
            try
            {
                var c = (Credential)Marshal.PtrToStructure(p, typeof(Credential));
                if (c.BlobSize <= 0 || c.Blob == IntPtr.Zero) return "";
                var b = new byte[c.BlobSize];
                Marshal.Copy(c.Blob, b, 0, b.Length);
                return Encoding.UTF8.GetString(b);
            }
            finally { CredFree(p); }
        }

        // null or "" deletes it. False when Windows refused (e.g. over its 2560-byte limit)
        public static bool Set(string name, string value)
        {
            string target = "Glass/" + name;
            if (string.IsNullOrEmpty(value)) return CredDeleteW(target, Generic, 0) || Marshal.GetLastWin32Error() == NotFound;
            byte[] b = Encoding.UTF8.GetBytes(value);
            var c = new Credential { Type = Generic, TargetName = target, BlobSize = b.Length, Blob = Marshal.AllocHGlobal(b.Length), Persist = LocalMachine };
            try { Marshal.Copy(b, 0, c.Blob, b.Length); return CredWriteW(ref c, 0); }
            finally { Marshal.Copy(new byte[b.Length], 0, c.Blob, b.Length); Marshal.FreeHGlobal(c.Blob); } // (the secret doesn't linger in freed memory)
        }

        // --shot self-check: write, read back, delete a throwaway credential (no real secret)
        public static string Check()
        {
            string name = "check-" + Guid.NewGuid().ToString("N");
            try
            {
                bool ok = Set(name, "x é 1") && Get(name) == "x é 1" && Set(name, null) && Get(name) == "" && Set(name, "");
                return (ok ? "PASS" : "FAIL") + " Credential Manager round trip";
            }
            finally { Set(name, null); }
        }
    }
}
