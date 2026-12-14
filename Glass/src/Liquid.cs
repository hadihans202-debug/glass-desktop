// Liquid Glass: a pixel shader that draws the glass shape itself (rounded box from a signed distance field):
// clear centre, light bent inward along a curved rim, a directional highlight, a soft halo and a drop shadow.
// The backdrop is a capture of what's really behind the window (the window hides itself from that capture).
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Media.Media3D;

namespace Glass
{
    // D3DCompile takes ~200 ms on a first opening. Only native bytecode preparation runs on
    // the pool. One compiler at a time, retryable after failure, no UI or dispatcher dependency.
    internal static class LiquidProgram
    {
        const string Hlsl = @"
sampler2D input : register(s0);
float4 Win : register(c0);    // window w,h, shape x,y (DIP)
float4 Shape : register(c1);  // shape w,h, corner radius, rim width
float4 Look : register(c2);   // refraction, blur, shadow size, shadow opacity
float4 Light : register(c3);  // light dir x,y, highlight strength, milkiness
float4 Tint : register(c4);   // colour wash rgb, strength (0: none)
float4 Form : register(c5);   // x: 1 = squircle corners (iPhone style)
// Rounded box. Squircle: the corner is a superellipse (power 4: the bend starts earlier and is smoother, Apple's
// 'continuous' corner); it eases back to a circle as the corners meet, so pills stay round-ended
float sdBox(float2 p, float2 b, float r)
{
    float2 q = abs(p) - b + r;
    float2 m = max(q, 0.0001);
    float k = Form.x > 0.5 ? lerp(4.0, 2.0, saturate((r / min(b.x, b.y) - 0.7) / 0.3)) : 2.0;
    return pow(pow(m.x, k) + pow(m.y, k), 1.0 / k) + min(max(q.x, q.y), 0) - r;
}
float4 main(float2 uv : TEXCOORD) : COLOR
{
    float2 px = uv * Win.xy;
    float2 hs = Shape.xy * 0.5;
    float2 p = px - (Win.zw + hs);
    float r = min(Shape.z * (Form.x > 0.5 ? 1.25 : 1.0), min(hs.x, hs.y)); // (a squircle needs a longer corner to look as round)
    float d = sdBox(p, hs, r);
    if (d > 0.5)
    {
        if (Look.w <= 0) return float4(0, 0, 0, 0);
        float ds = sdBox(p - float2(0, Look.z * 0.3), hs, r);
        // (and down to 0 before the window's edge, its 26 px margin less the drop: cut there by the window region it showed as a square)
        float s = Look.w * exp(-max(ds, 0) / (Look.z * 0.42)) * saturate(1 - max(ds, 0) / (Look.z * 0.7));
        return float4(0, 0, 0, s < 0.01 ? 0 : s); // exactly 0 past the shadow: Windows sends clicks through only fully clear pixels
    }
    float dx = sdBox(p + float2(1, 0), hs, r) - sdBox(p - float2(1, 0), hs, r);
    float dy = sdBox(p + float2(0, 1), hs, r) - sdBox(p - float2(0, 1), hs, r);
    float2 n = normalize(float2(dx, dy) + 0.00001);
    float edge = saturate(1 + d / Shape.w);
    float2 suv = (px - n * Look.x * smoothstep(0.0, 1.0, edge) * edge) / Win.xy;
    float bx = Look.y / Win.x, by = Look.y / Win.y;
    float4 col = tex2D(input, suv) * 0.2;
    col += tex2D(input, suv + float2(bx, 0)) * 0.1; col += tex2D(input, suv - float2(bx, 0)) * 0.1;
    col += tex2D(input, suv + float2(0, by)) * 0.1; col += tex2D(input, suv - float2(0, by)) * 0.1;
    col += tex2D(input, suv + float2(bx, by)) * 0.1; col += tex2D(input, suv - float2(bx, by)) * 0.1;
    col += tex2D(input, suv + float2(bx, -by)) * 0.1; col += tex2D(input, suv + float2(-bx, by)) * 0.1;
    col.rgb = Light.w >= 0 ? lerp(col.rgb, float3(1, 1, 1), Light.w) : col.rgb * (1 + Light.w);
    col.rgb = lerp(col.rgb, Tint.rgb, Tint.w);
    float band = smoothstep(-3.5, -0.6, d);
    float2 L = normalize(Light.xy);
    float lit = pow(saturate(dot(n, L)), 2) + 0.45 * pow(saturate(dot(n, -L)), 2);
    col.rgb += band * (0.18 + 0.82 * lit) * Light.z + pow(edge, 5) * 0.16;
    float a = saturate(0.5 - d);
    return float4(saturate(col.rgb) * a, a);
}";

        [DllImport("d3dcompiler_47.dll", CharSet = CharSet.Ansi)]
        static extern int D3DCompile(byte[] src, IntPtr len, string name, IntPtr defines, IntPtr include, string entry, string target, int f1, int f2, out IntPtr code, out IntPtr errors);
        [ComImport, Guid("8BA5FB08-5195-40e2-AC58-0D989C3A0102"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        interface ID3DBlob { [PreserveSig] IntPtr GetBufferPointer(); [PreserveSig] IntPtr GetBufferSize(); }

        static readonly object gate = new object();
        static byte[] compiled;
        internal static void Prepare()
        {
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                try { Bytes(); }
                catch (Exception e) { Log.Write(e); }
            });
        }

        internal static byte[] Bytes()
        {
            lock (gate) return compiled ?? (compiled = Compile());
        }

        static byte[] Compile()
        {
            IntPtr code, errors;
            byte[] src = Encoding.ASCII.GetBytes(Hlsl);
            int hr = D3DCompile(src, new IntPtr(src.Length), "liquid", IntPtr.Zero, IntPtr.Zero, "main", "ps_3_0", 1 << 15, 0, out code, out errors);
            ID3DBlob blob = null;
            try
            {
                if (hr != 0 && errors == IntPtr.Zero) Marshal.ThrowExceptionForHR(hr);
                blob = (ID3DBlob)Marshal.GetObjectForIUnknown(hr == 0 ? code : errors);
                if (hr != 0) throw new InvalidOperationException("liquid shader: " + Marshal.PtrToStringAnsi(blob.GetBufferPointer()));
                var bytes = new byte[blob.GetBufferSize().ToInt64()];
                Marshal.Copy(blob.GetBufferPointer(), bytes, 0, bytes.Length);
                return bytes;
            }
            finally
            {
                if (blob != null) Marshal.ReleaseComObject(blob);
                if (code != IntPtr.Zero) Marshal.Release(code);
                if (errors != IntPtr.Zero) Marshal.Release(errors);
            }
        }
    }

    public class LiquidEffect : ShaderEffect
    {
        static PixelShader shader;
        static PixelShader Shader()
        {
            if (shader != null) return shader;
            var result = new PixelShader();
            using (var stream = new MemoryStream(LiquidProgram.Bytes(), false)) result.SetStreamSource(stream);
            result.Freeze();
            return shader = result;
        }

        static DependencyProperty Reg(string name, int slot)
        {
            return DependencyProperty.Register(name, typeof(Point4D), typeof(LiquidEffect), new UIPropertyMetadata(new Point4D(), PixelShaderConstantCallback(slot)));
        }
        public static readonly DependencyProperty InputProperty = RegisterPixelShaderSamplerProperty("Input", typeof(LiquidEffect), 0);
        public static readonly DependencyProperty WinProperty = Reg("Win", 0), ShapeProperty = Reg("Shape", 1), LookProperty = Reg("Look", 2), LightProperty = Reg("Light", 3),
            TintProperty = Reg("Tint", 4), FormProperty = Reg("Form", 5);

        public LiquidEffect()
        {
            PixelShader = Shader();
            UpdateShaderValue(InputProperty);
            // Golden Gate defaults: clear centre, moderate bend at the rim, light from the top left
            SetValue(LookProperty, new Point4D(9, GlassWindow.Blur, 26, 0.30));
            SetValue(LightProperty, new Point4D(-0.55, -0.85, 0.55, 0.05));
        }

        public void Place(double winW, double winH, Rect shape, double radius, bool shadow)
        {
            SetValue(WinProperty, new Point4D(winW, winH, shape.X, shape.Y));
            SetValue(ShapeProperty, new Point4D(Math.Max(1, shape.Width), Math.Max(1, shape.Height), radius, Math.Min(26, Math.Min(shape.Width, shape.Height) / 2)));
            SetValue(FormProperty, new Point4D(Theme.IPhone ? 1 : 0, 0, 0, 0));
            if (!shadow) { var l = (Point4D)GetValue(LookProperty); l.W = 0; SetValue(LookProperty, l); }
        }
    }

    // GPU see-through windows. WPF's own see-through windows (AllowsTransparency) are read back from the GPU and copied
    // by the CPU on every frame they change: the dock's magnification and the menus' spring were held back by that copy.
    // Here the window is ordinary (drawn straight by the GPU) and DWM blends its clear pixels with what's behind. Clear
    // pixels no longer let clicks through, so a window region trims the window to the part that should take clicks.
    public static class SeeThrough
    {
        public static void Compose(IntPtr h)
        {
            HwndSource.FromHwnd(h).CompositionTarget.BackgroundColor = Colors.Transparent;
            var m = new MARGINS { L = -1, R = -1, T = -1, B = -1 };
            Native.DwmExtendFrameIntoClientArea(h, ref m);
            int corner = 1; Native.DwmSetWindowAttribute(h, 33, ref corner, 4); // DWMWA_WINDOW_CORNER_PREFERENCE: not rounded
            int none = unchecked((int)0xFFFFFFFE); Native.DwmSetWindowAttribute(h, 34, ref none, 4); // DWMWA_BORDER_COLOR: none
        }

        // Trims the window to r (WPF units, window coordinates); only when the pixels change (it can run every frame)
        public static void Clip(IntPtr h, Rect r, double dpi, ref Int32Rect last)
        {
            if (h == IntPtr.Zero || r.IsEmpty) return;
            var px = new Int32Rect((int)Math.Floor(r.X * dpi), (int)Math.Floor(r.Y * dpi), (int)Math.Ceiling(r.Width * dpi) + 1, (int)Math.Ceiling(r.Height * dpi) + 1);
            if (px == last) return;
            last = px;
            IntPtr rgn = Native.CreateRectRgn(px.X, px.Y, px.X + px.Width, px.Y + px.Height);
            if (Native.SetWindowRgn(h, rgn, true) == 0) Native.DeleteObject(rgn); // (Windows owns it once set)
        }
    }

    // What's on screen behind a window, without the window itself, softened by downscaling
    public static class Backdrop
    {
        // The same read on a pool thread, handed back on the UI thread. On the UI thread the two DWM waits and the screen
        // read held it 2-4 frames: every widget refresh (each 5 s) made the dock, the Now Bar and open menus hitch.
        // One read per window at a time (called on the UI thread only): a second one overlapping would see the window
        // after the first let it back into captures, i.e. the window inside its own glass. Skipped reads: done isn't called.
        static readonly System.Collections.Generic.HashSet<IntPtr> reading = new System.Collections.Generic.HashSet<IntPtr>();
        public static void CaptureLater(IntPtr h, Int32Rect rect, int soften, System.Windows.Threading.Dispatcher ui, Action<BitmapSource> done)
        {
            if (!reading.Add(h)) return;
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                BitmapSource bs = null;
                try { bs = Capture(h, rect, true, soften); }
                finally { ui.BeginInvoke(new Action(() => { reading.Remove(h); if (bs != null) done(bs); })); }
            });
        }
        [DllImport("user32.dll")] static extern bool SetWindowDisplayAffinity(IntPtr h, int affinity);
        [DllImport("dwmapi.dll")] static extern int DwmFlush();
        [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
        [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
        [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr o);
        [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
        [DllImport("gdi32.dll")] static extern int SetStretchBltMode(IntPtr dc, int mode);
        [DllImport("gdi32.dll")] static extern bool SetBrushOrgEx(IntPtr dc, int x, int y, IntPtr old);
        [DllImport("gdi32.dll")] static extern bool StretchBlt(IntPtr dst, int x, int y, int w, int h, IntPtr src, int sx, int sy, int sw, int sh, int rop);

        // rect is in physical pixels. visible = the window is on screen and must hide itself from the capture.
        // shortcut: while hidden from capture (~2 frames) screen recorders miss this window; fine at a few captures a minute
        // Read straight at the small size (GDI halftone = averaging, like the old full-size copy + bilinear shrink):
        // no full-size picture (a full-screen read held ~40 MB for a moment), about a third of the CPU
        public static BitmapSource Capture(IntPtr h, Int32Rect rect, bool visible, int soften)
        {
            if (rect.Width <= 0 || rect.Height <= 0) return null;
            int w = Math.Max(1, rect.Width / soften), hgt = Math.Max(1, rect.Height / soften);
            IntPtr screen = IntPtr.Zero, mem = IntPtr.Zero, bmp = IntPtr.Zero;
            try
            {
                if (visible) { SetWindowDisplayAffinity(h, 0x11); DwmFlush(); DwmFlush(); } // WDA_EXCLUDEFROMCAPTURE
                screen = Native.GetDC(IntPtr.Zero);
                mem = CreateCompatibleDC(screen);
                bmp = CreateCompatibleBitmap(screen, w, hgt);
                if (mem == IntPtr.Zero || bmp == IntPtr.Zero) return null;
                IntPtr old = SelectObject(mem, bmp);
                SetStretchBltMode(mem, 4); // HALFTONE
                SetBrushOrgEx(mem, 0, 0, IntPtr.Zero);
                bool read = StretchBlt(mem, 0, 0, w, hgt, screen, rect.X, rect.Y, rect.Width, rect.Height, 0x00CC0020); // SRCCOPY
                SelectObject(mem, old);
                if (visible) { SetWindowDisplayAffinity(h, 0); visible = false; }
                if (!read) return null; // lock screen or a permission prompt: nothing to capture
                var bi = new Native.BITMAPINFOHEADER { biSize = Marshal.SizeOf(typeof(Native.BITMAPINFOHEADER)), biWidth = w, biHeight = -hgt, biPlanes = 1, biBitCount = 32 };
                var bits = new byte[w * hgt * 4];
                if (Native.GetDIBits(mem, bmp, 0, hgt, bits, ref bi, 0) != hgt) return null;
                BitmapSource bs = BitmapSource.Create(w, hgt, 96, 96, PixelFormats.Bgr32, null, bits, w * 4); // (GDI leaves alpha 0: Bgr32 ignores it)
                bs.Freeze();
                return bs;
            }
            catch (Exception e) { Log.Write(e); return null; }
            finally
            {
                if (visible) SetWindowDisplayAffinity(h, 0);
                if (bmp != IntPtr.Zero) Native.DeleteObject(bmp);
                if (mem != IntPtr.Zero) DeleteDC(mem);
                if (screen != IntPtr.Zero) Native.ReleaseDC(IntPtr.Zero, screen);
            }
        }
    }
}
