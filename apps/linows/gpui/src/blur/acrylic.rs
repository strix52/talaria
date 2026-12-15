//! The Acrylic recipe on the host backdrop brush, the layers WinUI's
//! AcrylicBrush puts over the blurred desktop: a saturation lift, a
//! luminosity layer that pulls the desktop's brightness towards the tint's,
//! and a faint noise texture so the glass reads as a material rather than a
//! smear. DWM runs it on the GPU; Talaria does nothing per frame.
//!
//! Windows Composition takes effects as Direct2D effect descriptions. Win2D
//! is the usual source of those; this module describes the four it needs.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Foundation::{IPropertyValue, PropertyValue, Size, TypedEventHandler};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
};
use windows::UI::Composition::{
    CompositionBrush, CompositionDrawingSurface, CompositionEffectSourceParameter,
    CompositionGraphicsDevice, CompositionStretch, CompositionSurfaceBrush, Compositor,
    RenderingDeviceReplacedEventArgs,
};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG, HMODULE, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BLEND_MODE_LUMINOSITY, D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED,
    D2D1_COMPOSITE_MODE_SOURCE_OVER,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Blend, CLSID_D2D1Border, CLSID_D2D1ColorMatrix, CLSID_D2D1Composite, CLSID_D2D1Flood,
    D2D1_BORDER_EDGE_MODE_WRAP,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositionGraphicsDeviceInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

use crate::blur::{ACRYLIC_LUMINOSITY, ACRYLIC_NOISE, ACRYLIC_SATURATION};

const BACKDROP: &str = "Backdrop";
const NOISE: &str = "Noise";
/// The noise tile's side, WinUI's size.
const NOISE_SIDE: u32 = 256;

/// One property of a Direct2D effect, in the form Composition reads it.
enum Property {
    UInt(u32),
    Floats(Vec<f32>),
    Bool(bool),
}

/// A Direct2D effect by its class id, with its properties in index order and
/// its inputs, bottom first.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id: GUID,
    properties: Vec<Property>,
    sources: Vec<IGraphicsEffectSource>,
    name: Mutex<HSTRING>,
}

impl Effect {
    fn source(
        id: GUID,
        properties: Vec<Property>,
        sources: Vec<IGraphicsEffectSource>,
    ) -> IGraphicsEffectSource {
        Self {
            id,
            properties,
            sources,
            name: Mutex::new(HSTRING::new()),
        }
        .into()
    }
}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.lock().unwrap_or_else(|p| p.into_inner()).clone())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.lock().unwrap_or_else(|p| p.into_inner()) = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }

    /// Only asked for animated properties, and nothing here animates.
    fn GetNamedPropertyMapping(
        &self,
        _name: &PCWSTR,
        _index: *mut u32,
        _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        Err(E_INVALIDARG.into())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.properties.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        let value = match self.properties.get(index as usize) {
            Some(Property::UInt(value)) => PropertyValue::CreateUInt32(*value)?,
            Some(Property::Floats(values)) => PropertyValue::CreateSingleArray(values)?,
            Some(Property::Bool(value)) => PropertyValue::CreateBoolean(*value)?,
            None => return Err(E_BOUNDS.into()),
        };
        value.cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources
            .get(index as usize)
            .cloned()
            .ok_or_else(|| E_BOUNDS.into())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}

fn parameter(name: &str) -> Result<IGraphicsEffectSource> {
    CompositionEffectSourceParameter::Create(&HSTRING::from(name))?.cast()
}

/// A colour matrix that scales saturation by `s` and keeps each colour's
/// luminance (Rec. 709 weights), as Win2D's saturation does; Direct2D's own
/// saturation effect stops at 1.
fn saturation_matrix(s: f32) -> Vec<f32> {
    let [r, g, b] = [0.2126, 0.7152, 0.0722].map(|w: f32| w * (1.0 - s));
    #[rustfmt::skip]
    let matrix = vec![
        r + s, r,     r,     0.0,
        g,     g + s, g,     0.0,
        b,     b,     b + s, 0.0,
        0.0,   0.0,   0.0,   1.0,
        0.0,   0.0,   0.0,   0.0,
    ];
    matrix
}

/// The recipe over the backdrop, toned to `tint`; with `noise`, the noise
/// tile over the top.
fn recipe(tint: [f32; 3], noise: bool) -> Result<IGraphicsEffect> {
    let saturated = Effect::source(
        CLSID_D2D1ColorMatrix,
        vec![
            Property::Floats(saturation_matrix(ACRYLIC_SATURATION)),
            Property::UInt(D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED.0 as u32),
            Property::Bool(true),
        ],
        vec![parameter(BACKDROP)?],
    );
    let tone = Effect::source(
        CLSID_D2D1Flood,
        vec![Property::Floats(vec![
            tint[0],
            tint[1],
            tint[2],
            ACRYLIC_LUMINOSITY,
        ])],
        Vec::new(),
    );
    // The desktop keeps its hues and takes part of the tint's brightness.
    let toned = Effect::source(
        CLSID_D2D1Blend,
        vec![Property::UInt(D2D1_BLEND_MODE_LUMINOSITY.0 as u32)],
        vec![saturated, tone],
    );
    let top = if noise {
        let tiled = Effect::source(
            CLSID_D2D1Border,
            vec![
                Property::UInt(D2D1_BORDER_EDGE_MODE_WRAP.0 as u32),
                Property::UInt(D2D1_BORDER_EDGE_MODE_WRAP.0 as u32),
            ],
            vec![parameter(NOISE)?],
        );
        Effect::source(
            CLSID_D2D1Composite,
            vec![Property::UInt(D2D1_COMPOSITE_MODE_SOURCE_OVER.0 as u32)],
            vec![toned, tiled],
        )
    } else {
        toned
    };
    top.cast()
}

/// The noise tile: grey grain at [`ACRYLIC_NOISE`] alpha, premultiplied.
fn noise_pixels() -> Vec<u8> {
    let alpha = (ACRYLIC_NOISE * 255.0).round() as u32;
    // xorshift: the same grain every run, no extra crate.
    let mut state: u32 = 0x9E37_79B9;
    let mut pixels = Vec::with_capacity((NOISE_SIDE * NOISE_SIDE * 4) as usize);
    for _ in 0..NOISE_SIDE * NOISE_SIDE {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let grey = ((state >> 24) * alpha / 255) as u8;
        pixels.extend_from_slice(&[grey, grey, grey, alpha as u8]);
    }
    pixels
}

fn d3d_device(driver: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.ok_or_else(|| E_INVALIDARG.into())
}

fn any_d3d_device() -> Result<ID3D11Device> {
    d3d_device(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| d3d_device(D3D_DRIVER_TYPE_WARP))
}

/// Draws the grain into `surface` with `d3d`, the device it lives on.
fn draw(d3d: &ID3D11Device, surface: &CompositionDrawingSurface) -> Result<()> {
    let interop = surface.cast::<ICompositionDrawingSurfaceInterop>()?;
    let mut offset = POINT::default();
    let texture: ID3D11Texture2D = unsafe { interop.BeginDraw(None, &mut offset)? };
    let (left, top) = (offset.x as u32, offset.y as u32);
    let area = D3D11_BOX {
        left,
        top,
        front: 0,
        right: left + NOISE_SIDE,
        bottom: top + NOISE_SIDE,
        back: 1,
    };
    let pixels = noise_pixels();
    unsafe {
        d3d.GetImmediateContext()?.UpdateSubresource(
            &texture,
            0,
            Some(&area),
            pixels.as_ptr().cast(),
            NOISE_SIDE * 4,
            0,
        );
        interop.EndDraw()
    }
}

/// The noise tile as a brush. The surface's pixels live on the GPU, so a
/// driver update, a GPU reset or a sleep can drop them: [`Noise::heal`]
/// notices that and draws the tile again.
pub struct Noise {
    d3d: ID3D11Device,
    device: CompositionGraphicsDevice,
    surface: CompositionDrawingSurface,
    brush: CompositionSurfaceBrush,
    /// Set when Composition reports a new rendering device.
    replaced: Arc<AtomicBool>,
    token: i64,
}

impl Noise {
    pub fn new(compositor: &Compositor) -> Result<Self> {
        let d3d = any_d3d_device()?;
        let device = unsafe {
            compositor
                .cast::<ICompositorInterop>()?
                .CreateGraphicsDevice(&d3d.cast::<IDXGIDevice>()?)?
        };
        let side = NOISE_SIDE as f32;
        let surface = device.CreateDrawingSurface(
            Size {
                Width: side,
                Height: side,
            },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        draw(&d3d, &surface)?;
        let replaced = Arc::new(AtomicBool::new(false));
        let flag = replaced.clone();
        let token = device.RenderingDeviceReplaced(&TypedEventHandler::<
            CompositionGraphicsDevice,
            RenderingDeviceReplacedEventArgs,
        >::new(move |_, _| {
            flag.store(true, Ordering::Relaxed);
            Ok(())
        }))?;
        let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        Ok(Self {
            d3d,
            device,
            surface,
            brush,
            replaced,
            token,
        })
    }

    /// Call from each frame that commits the cards. When the GPU device was
    /// lost, hands Composition a new one; when the device was replaced, by
    /// that or by Windows, draws the grain again. Costs one device query
    /// otherwise.
    pub fn heal(&mut self) -> Result<()> {
        if unsafe { self.d3d.GetDeviceRemovedReason() }.is_err() {
            let d3d = any_d3d_device()?;
            unsafe {
                self.device
                    .cast::<ICompositionGraphicsDeviceInterop>()?
                    .SetRenderingDevice(&d3d)?;
            }
            self.d3d = d3d;
            self.replaced.store(true, Ordering::Relaxed);
        }
        if self.replaced.swap(false, Ordering::Relaxed)
            && let Err(err) = draw(&self.d3d, &self.surface)
        {
            // Try again next frame.
            self.replaced.store(true, Ordering::Relaxed);
            return Err(err);
        }
        Ok(())
    }
}

impl Drop for Noise {
    fn drop(&mut self) {
        let _ = self.device.RemoveRenderingDeviceReplaced(self.token);
    }
}

/// The recipe over `backdrop` as one brush, toned to `tint`, with the noise
/// where there is a tile.
pub fn brush(
    compositor: &Compositor,
    backdrop: &CompositionBrush,
    noise: Option<&Noise>,
    tint: [f32; 3],
) -> Result<CompositionBrush> {
    let factory = compositor.CreateEffectFactory(&recipe(tint, noise.is_some())?)?;
    let brush = factory.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from(BACKDROP), backdrop)?;
    if let Some(noise) = noise {
        brush.SetSourceParameter(&HSTRING::from(NOISE), &noise.brush)?;
    }
    brush.cast()
}
