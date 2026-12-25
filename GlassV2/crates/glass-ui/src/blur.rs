use windows::{
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::*,
    UI::Composition::*,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{
                CLSID_D2D1AlphaMask, CLSID_D2D1Blend, CLSID_D2D1ColorMatrix,
                CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation, CLSID_D2D12DAffineTransform,
                Common::D2D1_BLEND_MODE_SOFT_LIGHT,
            },
            Dwm::*,
        },
        System::WinRT::Graphics::Direct2D::*,
    },
    core::*,
};

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Blur(IGraphicsEffectSource, Filter, Option<IGraphicsEffectSource>);
#[derive(Clone, Copy)]
enum Filter {
    Mask,
    Lens,
    Gaussian(f32),
    Saturation,
    Wash,
    Shine,
}
impl IGraphicsEffectSource_Impl for Blur_Impl {}
impl IGraphicsEffect_Impl for Blur_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(match self.1 {
            Filter::Mask => h!("Mask"),
            Filter::Lens => h!("Lens"),
            Filter::Gaussian(_) => h!("Blur"),
            Filter::Saturation => h!("Saturation"),
            Filter::Wash => h!("Wash"),
            Filter::Shine => h!("Shine"),
        }
        .clone())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl IGraphicsEffectD2D1Interop_Impl for Blur_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(match self.1 {
            Filter::Mask => CLSID_D2D1AlphaMask,
            Filter::Lens => CLSID_D2D12DAffineTransform,
            Filter::Gaussian(_) => CLSID_D2D1GaussianBlur,
            Filter::Saturation => CLSID_D2D1Saturation,
            Filter::Wash => CLSID_D2D1Blend,
            Filter::Shine => CLSID_D2D1ColorMatrix,
        })
    }
    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        if index.is_null() || mapping.is_null() || name.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: the synchronous effect callback provides a nul-terminated property and writable outputs.
        unsafe {
            let key = match self.1 {
                Filter::Mask | Filter::Shine => return Err(E_INVALIDARG.into()),
                Filter::Lens => w!("TransformMatrix"),
                Filter::Gaussian(_) => w!("BlurAmount"),
                Filter::Saturation => w!("Saturation"),
                Filter::Wash => w!("Mode"),
            };
            if name.as_wide() != key.as_wide() {
                return Err(E_INVALIDARG.into());
            }
            *index = if matches!(self.1, Filter::Lens) { 2 } else { 0 };
            *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
        }
        Ok(())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(match self.1 {
            Filter::Mask => 0,
            Filter::Lens => 4,
            Filter::Gaussian(_) | Filter::Shine => 3,
            Filter::Saturation | Filter::Wash => 1,
        })
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        if index >= self.GetPropertyCount()? {
            return Err(E_INVALIDARG.into());
        }
        if let Filter::Lens = self.1 {
            return match index {
                0 | 1 => PropertyValue::CreateUInt32(1)?.cast(),
                2 => PropertyValue::CreateSingleArray(&[1., 0., 0., 1., 0., 0.])?.cast(),
                _ => PropertyValue::CreateSingle(0.)?.cast(),
            };
        }
        if let Filter::Shine = self.1 {
            return match index {
                0 => PropertyValue::CreateSingleArray(&SHINE)?.cast(),
                1 => PropertyValue::CreateUInt32(1)?.cast(), // premultiplied
                _ => PropertyValue::CreateBoolean(true)?.cast(), // clamped
            };
        }
        match index {
            0 => PropertyValue::CreateSingle(match self.1 {
                Filter::Mask | Filter::Lens | Filter::Shine => unreachable!(),
                Filter::Gaussian(v) => v,
                Filter::Saturation => 1.42,
                Filter::Wash => {
                    return PropertyValue::CreateUInt32(D2D1_BLEND_MODE_SOFT_LIGHT.0 as u32)?
                        .cast();
                }
            })?
            .cast(),
            1 => PropertyValue::CreateUInt32(1)?.cast(), // balanced
            2 => PropertyValue::CreateUInt32(1)?.cast(), // hard border
            _ => Err(E_INVALIDARG.into()),
        }
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1 + u32::from(self.2.is_some()))
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 1 {
            return self.2.clone().ok_or(E_INVALIDARG.into());
        }
        if index != 0 {
            return Err(E_INVALIDARG.into());
        }
        Ok(self.0.clone())
    }
}

/// White whose alpha is how bright the scene lighting made a pixel: a bevel may add light,
/// never lay grey over what is behind.
#[rustfmt::skip]
const SHINE: [f32; 20] = [
    0., 0., 0., 1., // red's part of R G B A
    0., 0., 0., 0.,
    0., 0., 0., 0.,
    0., 0., 0., 0.,
    1., 1., 1., 0., // constant
];
pub(super) fn shine(lit: &IGraphicsEffect) -> Result<IGraphicsEffect> {
    Ok(Blur(lit.cast()?, Filter::Shine, None).into())
}
pub(super) fn enable(hwnd: HWND) -> Result<()> {
    let value = 1i32;
    // SAFETY: synchronous read of the attribute on this live host.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&raw const value).cast(),
            4,
        )?;
    }
    Ok(())
}
/// `amount` 0: a blur whose radius is the brush property `Blur.BlurAmount` (the glass level).
pub(super) fn factory(c: &Compositor, amount: f32, wash: bool) -> Result<CompositionEffectFactory> {
    let source = CompositionEffectSourceParameter::Create(h!("Source"))?;
    let blur: IGraphicsEffect = Blur(source.cast()?, Filter::Gaussian(amount), None).into();
    let mut effect: IGraphicsEffect = Blur(blur.cast()?, Filter::Saturation, None).into();
    if wash {
        let tint = CompositionEffectSourceParameter::Create(h!("Tint"))?;
        effect = Blur(effect.cast()?, Filter::Wash, Some(tint.cast()?)).into();
    }
    if amount == 0. {
        let keys = vec![HSTRING::from("Blur.BlurAmount")].into();
        c.CreateEffectFactoryWithProperties(&effect, Some(&keys))
    } else {
        c.CreateEffectFactory(&effect)
    }
}
// LayerVisual binds Backdrop to its isolated children. Transform the sampled
// pixels before masking so the lens bends the scene while the contour stays put.
pub(super) fn lens_factory(c: &Compositor) -> Result<CompositionEffectFactory> {
    let source = CompositionEffectSourceParameter::Create(h!("Backdrop"))?;
    let field = CompositionEffectSourceParameter::Create(h!("Field"))?;
    let moved: IGraphicsEffect = Blur(source.cast()?, Filter::Lens, None).into();
    let effect: IGraphicsEffect = Blur(moved.cast()?, Filter::Mask, Some(field.cast()?)).into();
    let keys = vec![HSTRING::from("Lens.TransformMatrix")].into();
    c.CreateEffectFactoryWithProperties(&effect, Some(&keys))
}
fn backdrop(
    materials: &crate::liquid::Materials,
    c: &Compositor,
    hwnd: HWND,
    root: &ContainerVisual,
) -> Result<()> {
    enable(hwnd)?;
    let brush = materials.backdrop(c, &c.CreateHostBackdropBrush()?.cast()?, 26, 0)?;
    let panel = c.CreateSpriteVisual()?;
    panel.SetRelativeSizeAdjustment(windows_numerics::Vector2::new(1., 1.))?;
    panel.SetBrush(&brush)?;
    root.Children()?.InsertAtBottom(&panel)
}

fn tint(light: bool, blur: bool) -> windows::UI::Color {
    let [r, g, b] = if light { [246, 249, 254] } else { [23, 30, 43] };
    windows::UI::Color {
        A: if blur { 105 } else { 255 },
        R: r,
        G: g,
        B: b,
    }
}
pub fn apply(
    materials: &crate::liquid::Materials,
    c: &Compositor,
    hwnd: HWND,
    root: &ContainerVisual,
) -> Result<()> {
    let light = materials.light_theme();
    let blur = materials.effects() && backdrop(materials, c, hwnd, root).is_ok();
    let panel = c.CreateSpriteVisual()?;
    panel.SetRelativeSizeAdjustment(windows_numerics::Vector2::new(1., 1.))?;
    panel.SetBrush(&c.CreateColorBrushWithColor(tint(light, blur))?)?;
    root.Children()?.InsertAtTop(&panel)
}
#[test]
fn fallback() {
    assert_eq!(tint(false, false).A, 255);
    assert!(tint(true, true).A < 255);
    assert!(tint(true, false).R > tint(false, false).R);
}
