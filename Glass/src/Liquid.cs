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
    public class LiquidEffect : ShaderEffect
    {
        const string Hlsl = @"
sampler2D input : register(s0);
float4 Win : register(c0);    // window w,h, shape x,y (DIP)
float4 Shape : register(c1);  // shape w,h, corner radius, rim width
float4 Look : register(c2);   // refraction, blur, shadow size, shadow opacity
float4 Light : register(c3);  // light dir x,y, highlight strength, milkiness
float sdBox(float2 p, float2 b, float r) { float2 q = abs(p) - b + r; return length(max(q, 0)) + min(max(q.x, q.y), 0) - r; }
float4 main(float2 uv : TEXCOORD) : COLOR
{
    float2 px = uv * Win.xy;
    float2 hs = Shape.xy * 0.5;
    float2 p = px - (Win.zw + hs);
    float r = min(Shape.z, min(hs.x, hs.y));
    float d = sdBox(p, hs, r);
    if (d > 0.5)
    {
        if (Look.w <= 0) return float4(0, 0, 0, 0);
        float ds = sdBox(p - float2(0, Look.z * 0.3), hs, r);
        float s = Look.w * exp(-max(ds, 0) / (Look.z * 0.42));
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

        static PixelShader shader;

        // Compiled once at start with Windows' own HLSL compiler (d3dcompiler_47 ships with Windows 10/11)
        static PixelShader Shader()
        {
            if (shader != null) return shader;
            IntPtr code, errors;
            byte[] src = Encoding.ASCII.GetBytes(Hlsl);
            if (D3DCompile(src, new IntPtr(src.Length), "liquid", IntPtr.Zero, IntPtr.Zero, "main", "ps_3_0", 1 << 15, 0, out code, out errors) != 0)
                throw new InvalidOperationException("liquid shader: " + Marshal.PtrToStringAnsi(((ID3DBlob)Marshal.GetObjectForIUnknown(errors)).GetBufferPointer()));
            var blob = (ID3DBlob)Marshal.GetObjectForIUnknown(code);
            var bytes = new byte[blob.GetBufferSize().ToInt64()];
            Marshal.Copy(blob.GetBufferPointer(), bytes, 0, bytes.Length);
            shader = new PixelShader();
            shader.SetStreamSource(new MemoryStream(bytes));
            shader.Freeze();
            return shader;
        }

        static DependencyProperty Reg(string name, int slot)
        {
            return DependencyProperty.Register(name, typeof(Point4D), typeof(LiquidEffect), new UIPropertyMetadata(new Point4D(), PixelShaderConstantCallback(slot)));
        }
        public static readonly DependencyProperty InputProperty = RegisterPixelShaderSamplerProperty("Input", typeof(LiquidEffect), 0);
        public static readonly DependencyProperty WinProperty = Reg("Win", 0), ShapeProperty = Reg("Shape", 1), LookProperty = Reg("Look", 2), LightProperty = Reg("Light", 3);

        public LiquidEffect()
        {
            PixelShader = Shader();
            UpdateShaderValue(InputProperty);
            // Golden Gate defaults: clear centre, moderate bend at the rim, light from the top left
            SetValue(LookProperty, new Point4D(9, 3, 26, 0.30));
            SetValue(LightProperty, new Point4D(-0.55, -0.85, 0.55, 0.05));
        }

        public void Place(double winW, double winH, Rect shape, double radius, bool shadow)
        {
            SetValue(WinProperty, new Point4D(winW, winH, shape.X, shape.Y));
            SetValue(ShapeProperty, new Point4D(Math.Max(1, shape.Width), Math.Max(1, shape.Height), radius, Math.Min(26, Math.Min(shape.Width, shape.Height) / 2)));
            if (!shadow) { var l = (Point4D)GetValue(LookProperty); l.W = 0; SetValue(LookProperty, l); }
        }
    }

    // What's on screen behind a window, without the window itself, softened by downscaling
    public static class Backdrop
    {
        [DllImport("user32.dll")] static extern bool SetWindowDisplayAffinity(IntPtr h, int affinity);
        [DllImport("dwmapi.dll")] static extern int DwmFlush();

        // rect is in physical pixels. visible = the window is on screen and must hide itself from the capture.
        // shortcut: while hidden from capture (~2 frames) screen recorders miss this window; fine at a few captures a minute
        public static BitmapSource Capture(IntPtr h, Int32Rect rect, bool visible, int soften)
        {
            if (rect.Width <= 0 || rect.Height <= 0) return null;
            try
            {
                if (visible) { SetWindowDisplayAffinity(h, 0x11); DwmFlush(); DwmFlush(); } // WDA_EXCLUDEFROMCAPTURE
                int w = Math.Max(1, rect.Width / soften), hgt = Math.Max(1, rect.Height / soften);
                using (var full = new System.Drawing.Bitmap(rect.Width, rect.Height))
                {
                    using (var g = System.Drawing.Graphics.FromImage(full)) g.CopyFromScreen(rect.X, rect.Y, 0, 0, full.Size);
                    if (visible) SetWindowDisplayAffinity(h, 0);
                    using (var small = new System.Drawing.Bitmap(w, hgt))
                    {
                        using (var g = System.Drawing.Graphics.FromImage(small))
                        {
                            g.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.HighQualityBilinear;
                            g.DrawImage(full, 0, 0, w, hgt);
                        }
                        IntPtr hb = small.GetHbitmap();
                        try
                        {
                            BitmapSource bs = Imaging.CreateBitmapSourceFromHBitmap(hb, IntPtr.Zero, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                            bs.Freeze();
                            return bs;
                        }
                        finally { Native.DeleteObject(hb); }
                    }
                }
            }
            catch (Exception e)
            {
                if (visible) SetWindowDisplayAffinity(h, 0);
                var w = e as System.ComponentModel.Win32Exception;
                if (w == null || w.NativeErrorCode != 6) Log.Write(e); // 6 "handle is invalid" = lock screen or a permission prompt: nothing to capture
                return null;
            }
        }
    }
}
