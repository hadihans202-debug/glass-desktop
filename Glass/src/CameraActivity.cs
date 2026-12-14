using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;

namespace Glass
{
    // Some Windows camera clients use Frame Server without updating ConsentStore.
    // Listen to the low-volume stream lifecycle provider, never to camera samples.
    internal static class CameraActivity
    {
        static readonly Guid Provider = new Guid("ec50b9c2-b123-4552-931f-c4826f70a67e");
        const ulong StreamKeyword = 0x400000000000;
        const uint RealTime = 0x100, RecordCallbackMode = 0x10000000;
        const uint StopTrace = 1, EnableProvider = 1, WnodeTracedGuid = 0x20000;
        static readonly string Name = "Glass.CameraActivity." + Process.GetCurrentProcess().SessionId;
        static readonly object Gate = new object();
        static readonly HashSet<Tuple<int, Guid, Guid, uint>> Streams = new HashSet<Tuple<int, Guid, Guid, uint>>();
        static readonly RecordCallback Callback = OnRecord;
        static ulong session, consumer = ulong.MaxValue;
        static bool attempted;

        [StructLayout(LayoutKind.Sequential)]
        struct TraceProperties
        {
            public uint WnodeSize, ProviderId;
            public ulong HistoricalContext;
            public long TimeStamp;
            public Guid Guid;
            public uint Clock, WnodeFlags, BufferSize, MinimumBuffers, MaximumBuffers,
                MaximumFileSize, LogFileMode, FlushTimer, EnableFlags, AgeLimit,
                NumberOfBuffers, FreeBuffers, EventsLost, BuffersWritten, LogBuffersLost, RealTimeBuffersLost;
            public IntPtr LoggerThreadId;
            public uint LogFileNameOffset, LoggerNameOffset;
        }

        // EVENT_TRACE_LOGFILEW on Windows x64. The intervening members are output-only.
        [StructLayout(LayoutKind.Explicit, Size = 448)]
        struct RealTimeLog
        {
            [FieldOffset(8)] public IntPtr LoggerName;
            [FieldOffset(28)] public uint ProcessTraceMode;
            [FieldOffset(424)] public IntPtr OnRecord;
        }

        [StructLayout(LayoutKind.Sequential)]
        struct Property
        {
            public ulong Name;
            public uint ArrayIndex, Reserved;
        }

        [UnmanagedFunctionPointer(CallingConvention.Winapi)] delegate void RecordCallback(IntPtr record);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
        static extern uint StartTraceW(out ulong handle, string name, IntPtr properties);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
        static extern uint ControlTraceW(ulong handle, string name, IntPtr properties, uint control);
        [DllImport("advapi32.dll")] static extern uint EnableTraceEx2(ulong handle, ref Guid provider, uint control, byte level, ulong any, ulong all, uint timeout, IntPtr parameters);
        [DllImport("advapi32.dll", ExactSpelling = true)] static extern ulong OpenTraceW(ref RealTimeLog log);
        [DllImport("advapi32.dll")] static extern uint ProcessTrace(ulong[] handles, uint count, IntPtr start, IntPtr end);
        [DllImport("advapi32.dll")] static extern uint CloseTrace(ulong handle);
        [DllImport("tdh.dll")] static extern uint TdhGetEventInformation(IntPtr record, uint count, IntPtr context, IntPtr info, ref uint size);
        [DllImport("tdh.dll")] static extern uint TdhGetProperty(IntPtr record, uint count, IntPtr context, uint propertyCount, ref Property property, uint bytes, [Out] byte[] data);

        static IntPtr Properties()
        {
            int header = Marshal.SizeOf(typeof(TraceProperties)), size = header + (Name.Length + 1) * sizeof(char);
            IntPtr p = Marshal.AllocHGlobal(size);
            Marshal.Copy(new byte[size], 0, p, size);
            Marshal.StructureToPtr(new TraceProperties
            {
                WnodeSize = (uint)size, WnodeFlags = WnodeTracedGuid, Clock = 1, BufferSize = 16,
                MinimumBuffers = 2, MaximumBuffers = 4, LogFileMode = RealTime, FlushTimer = 1, LoggerNameOffset = (uint)header
            }, p, false);
            return p;
        }

        public static void Start()
        {
            if (attempted) return;
            attempted = true;
            IntPtr props = Properties(), label = Marshal.StringToHGlobalUni(Name);
            try
            {
                uint status = StartTraceW(out session, Name, props);
                if (status == 183) // a previous Glass instance left its named session after a forced exit
                {
                    ControlTraceW(0, Name, props, StopTrace);
                    Marshal.FreeHGlobal(props);
                    props = Properties();
                    status = StartTraceW(out session, Name, props);
                }
                if (status != 0) { session = 0; Log.Write("Camera activity trace start: " + status); return; }

                var log = new RealTimeLog { LoggerName = label, ProcessTraceMode = RealTime | RecordCallbackMode,
                    OnRecord = Marshal.GetFunctionPointerForDelegate(Callback) };
                consumer = OpenTraceW(ref log);
                var provider = Provider;
                if (consumer == ulong.MaxValue || EnableTraceEx2(session, ref provider, EnableProvider, 5, StreamKeyword, 0, 0, IntPtr.Zero) != 0)
                {
                    Log.Write("Camera activity provider unavailable");
                    Stop();
                    attempted = true;
                    return;
                }
                ulong handle = consumer;
                new Thread(() => ProcessTrace(new[] { handle }, 1, IntPtr.Zero, IntPtr.Zero)) { IsBackground = true }.Start();
            }
            finally { Marshal.FreeHGlobal(label); Marshal.FreeHGlobal(props); }
        }

        public static void Stop()
        {
            attempted = false;
            if (session != 0)
            {
                IntPtr props = Properties();
                try { ControlTraceW(session, Name, props, StopTrace); }
                finally { Marshal.FreeHGlobal(props); session = 0; }
            }
            if (consumer != ulong.MaxValue) { CloseTrace(consumer); consumer = ulong.MaxValue; }
            lock (Gate) Streams.Clear();
        }

        public static bool Active
        {
            get
            {
                lock (Gate)
                {
                    Streams.RemoveWhere(stream => !Alive(stream.Item1));
                    return Streams.Count > 0;
                }
            }
        }

        static bool Alive(int id)
        {
            try { using (Process p = Process.GetProcessById(id)) return !p.HasExited; }
            catch (ArgumentException) { return false; }
            catch (InvalidOperationException) { return false; }
            catch (System.ComponentModel.Win32Exception) { return true; }
        }

        static bool Read(IntPtr record, string name, byte[] value)
        {
            IntPtr label = Marshal.StringToHGlobalUni(name);
            try
            {
                var property = new Property { Name = (ulong)label.ToInt64(), ArrayIndex = uint.MaxValue };
                return TdhGetProperty(record, 0, IntPtr.Zero, 1, ref property, (uint)value.Length, value) == 0;
            }
            finally { Marshal.FreeHGlobal(label); }
        }

        static string EventName(IntPtr info, int member, uint size)
        {
            uint offset = unchecked((uint)Marshal.ReadInt32(info, member));
            return offset >= 112 && offset < size ? Marshal.PtrToStringUni(IntPtr.Add(info, (int)offset)) : null;
        }

        static void OnRecord(IntPtr record)
        {
            if (Marshal.PtrToStructure<Guid>(IntPtr.Add(record, 24)) != Provider) return;
            uint size = 0;
            TdhGetEventInformation(record, 0, IntPtr.Zero, IntPtr.Zero, ref size);
            if (size < 112 || size > 65536) return;
            IntPtr info = Marshal.AllocHGlobal((int)size);
            try
            {
                if (TdhGetEventInformation(record, 0, IntPtr.Zero, info, ref size) != 0) return;
                string name = EventName(info, 92, size) ?? EventName(info, 68, size);
                if (name != "FSStreamStart" && name != "FSStreamStop") return;
                var context = new byte[16];
                var source = new byte[16];
                var pin = new byte[4];
                if (!Read(record, "ContextSession", context) || !Read(record, "SourceSessionId", source) || !Read(record, "PinIndex", pin)) return;
                var key = Tuple.Create(Marshal.ReadInt32(record, 12), new Guid(context), new Guid(source), BitConverter.ToUInt32(pin, 0));
                lock (Gate)
                {
                    if (name == "FSStreamStart")
                    {
                        var result = new byte[4];
                        if (Read(record, "HRESULT", result) && BitConverter.ToInt32(result, 0) >= 0) Streams.Add(key);
                    }
                    else Streams.Remove(key);
                }
            }
            finally { Marshal.FreeHGlobal(info); }
        }
    }
}
