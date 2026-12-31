//! GPU drawing. The window is three layers blended by Windows itself (DirectComposition):
//! the phone body, the video, and the toolbar. A new video frame only touches the video layer,
//! and nothing at all is drawn while the phone's screen is still.

use crate::sps::ColorInfo;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows_numerics::Matrix3x2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Layer {
    Body,
    Bar,
}

struct Surface {
    visual: IDCompositionVisual2,
    content: Option<(IDCompositionSurface, u32, u32)>,
}

impl Surface {
    /// `draw` works in 96-dpi units with the origin at the surface's top left.
    fn paint(
        &mut self,
        dcomp: &IDCompositionDesktopDevice,
        dwrite: &IDWriteFactory,
        size: (u32, u32),
        scale: f32,
        draw: impl FnOnce(&ID2D1DeviceContext, &IDWriteFactory) -> Result<()>,
    ) -> Result<()> {
        unsafe {
            if self.content.as_ref().is_none_or(|c| (c.1, c.2) != size) {
                let surface = dcomp.CreateSurface(size.0, size.1, FORMAT, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                self.visual.SetContent(&surface)?;
                self.content = Some((surface, size.0, size.1));
            }
            let surface = &self.content.as_ref().unwrap().0;
            let mut at = POINT::default();
            let dc: ID2D1DeviceContext = surface.BeginDraw(None, &mut at)?;
            dc.SetDpi(96.0, 96.0);
            dc.SetTransform(&Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: at.x as f32,
                M32: at.y as f32,
            });
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            let result = draw(&dc, dwrite);
            surface.EndDraw()?;
            result
        }
    }

    fn clear(&mut self) {
        if self.content.take().is_some() {
            unsafe {
                let _ = self.visual.SetContent(None);
            }
        }
    }
}

/// A second window drawn the same way: the menu.
pub struct Popup {
    _target: IDCompositionTarget,
    surface: Surface,
}

struct Picture {
    texture: ID3D11Texture2D,
    y: ID3D11ShaderResourceView,
    uv: ID3D11ShaderResourceView,
    /// Allocated size, which is the codec's padded size.
    size: (u32, u32),
    /// True once a frame has been copied in.
    filled: bool,
}

#[repr(C)]
struct Params {
    out_size: [f32; 2],
    uv_max: [f32; 2],
    half_texel: [f32; 2],
    tap: [f32; 2],
    rows: [[f32; 4]; 3],
    radius: f32,
    pad: [f32; 3],
}

pub struct Gfx {
    pub device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    pub dwrite: IDWriteFactory,
    dcomp: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    /// Black behind everything in full screen mode: a few pixels, stretched.
    backdrop: Surface,
    body: Surface,
    bar: Surface,
    bar_effect: IDCompositionEffectGroup,
    bar_opacity: f32,
    video_visual: IDCompositionVisual2,
    video_shown: bool,
    swapchain: IDXGISwapChain1,
    rtv: Option<ID3D11RenderTargetView>,
    out_size: (u32, u32),
    radius: f32,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    params: ID3D11Buffer,
    picture: Option<Picture>,
    /// Size of the video now arriving.
    video_size: (u32, u32),
    /// Video size the window is currently laid out for.
    laid_out_for: (u32, u32),
    color: ColorInfo,
    pub paused: bool,
}

// Every use goes through a Mutex, the D3D device has multithread protection switched on, and
// DirectComposition objects are free-threaded.
unsafe impl Send for Gfx {}

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const BACKDROP: u32 = 8;

/// True when the graphics card was reset or its driver replaced: nothing can be drawn with this device any more.
pub fn lost(e: &windows::core::Error) -> bool {
    [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DEVICE_HUNG, D2DERR_RECREATE_TARGET].contains(&e.code())
}

/// Picks the low-power GPU, which on laptops is also the one wired to the screen.
fn create_device() -> Result<ID3D11Device> {
    unsafe {
        let adapter: Option<IDXGIAdapter> = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|f| f.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER))
            .ok();
        let make = |adapter: Option<&IDXGIAdapter>, kind, flags| {
            let mut device = None;
            D3D11CreateDevice(
                adapter,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | flags,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .map(|_| device.unwrap())
        };
        let video = D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        match adapter {
            Some(a) => make(Some(&a), D3D_DRIVER_TYPE_UNKNOWN, video),
            None => make(None, D3D_DRIVER_TYPE_HARDWARE, video),
        }
        .or_else(|_| make(None, D3D_DRIVER_TYPE_HARDWARE, video))
        .or_else(|_| make(None, D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_FLAG(0)))
    }
}

impl Gfx {
    pub fn new(hwnd: HWND) -> Result<Gfx> {
        unsafe {
            let device = create_device()?;
            let ctx = device.GetImmediateContext()?;
            let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let dxgi: IDXGIDevice1 = device.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;

            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let d2d_device = d2d.CreateDevice(&dxgi)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice2(&d2d_device)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let root = dcomp.CreateVisual()?;
            let (body, video_visual, bar) = (dcomp.CreateVisual()?, dcomp.CreateVisual()?, dcomp.CreateVisual()?);
            let backdrop = dcomp.CreateVisual()?;
            root.AddVisual(&backdrop, false, None)?;
            root.AddVisual(&body, true, &backdrop)?;
            root.AddVisual(&video_visual, true, &body)?;
            root.AddVisual(&bar, true, &video_visual)?;
            target.SetRoot(&root)?;
            let bar_effect = dcomp.CreateEffectGroup()?;
            bar_effect.SetOpacity2(0.0)?;
            bar.SetEffect(&bar_effect)?;

            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let swapchain = factory.CreateSwapChainForComposition(
                &device,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: 16,
                    Height: 16,
                    Format: FORMAT,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;

            let (mut vs, mut ps, mut sampler, mut params) = (None, None, None, None);
            device.CreateVertexShader(include_bytes!("shaders/video_vs.cso"), None, Some(&mut vs))?;
            device.CreatePixelShader(include_bytes!("shaders/video_ps.cso"), None, Some(&mut ps))?;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Params>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut params),
            )?;

            Ok(Gfx {
                device,
                ctx,
                dwrite,
                dcomp,
                _target: target,
                backdrop: Surface { visual: backdrop, content: None },
                body: Surface { visual: body, content: None },
                bar: Surface { visual: bar, content: None },
                bar_effect,
                bar_opacity: 0.0,
                video_visual,
                video_shown: false,
                swapchain,
                rtv: None,
                out_size: (16, 16),
                radius: 0.0,
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                sampler: sampler.unwrap(),
                params: params.unwrap(),
                picture: None,
                video_size: (0, 0),
                laid_out_for: (0, 0),
                color: ColorInfo { bt709: true, full_range: false },
                paused: false,
            })
        }
    }

    pub fn commit(&self) {
        unsafe {
            let _ = self.dcomp.Commit();
        }
    }

    /// Redraws a layer.
    pub fn paint(
        &mut self,
        layer: Layer,
        pos: (i32, i32),
        size: (u32, u32),
        scale: f32,
        draw: impl FnOnce(&ID2D1DeviceContext, &IDWriteFactory) -> Result<()>,
    ) -> Result<()> {
        let s = if layer == Layer::Body { &mut self.body } else { &mut self.bar };
        unsafe {
            s.visual.SetOffsetX2(pos.0 as f32)?;
            s.visual.SetOffsetY2(pos.1 as f32)?;
        }
        s.paint(&self.dcomp, &self.dwrite, size, scale, draw)
    }

    pub fn hide_body(&mut self) {
        self.body.clear();
    }

    /// Fills a window of the given size with black, or shows nothing.
    pub fn set_backdrop(&mut self, size: Option<(i32, i32)>) -> Result<()> {
        let Some((w, h)) = size else {
            self.backdrop.clear();
            return Ok(());
        };
        if self.backdrop.content.is_none() {
            let black = D2D1_COLOR_F { a: 1.0, ..Default::default() };
            self.backdrop.paint(&self.dcomp, &self.dwrite, (BACKDROP, BACKDROP), 1.0, |dc, _| {
                unsafe { dc.Clear(Some(&black)) };
                Ok(())
            })?;
        }
        // One stretched pixel more on each side keeps the soft edge of the stretching out of view.
        let (sx, sy) = (w as f32 / (BACKDROP - 2) as f32, h as f32 / (BACKDROP - 2) as f32);
        unsafe { self.backdrop.visual.SetTransform2(&Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: -sx, M32: -sy }) }
    }

    /// Prepares another window for drawing. It fades in, which Windows' compositor does by itself.
    pub fn popup(&self, hwnd: HWND) -> Result<Popup> {
        unsafe {
            let target = self.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = self.dcomp.CreateVisual()?;
            let (effect, a) = (self.dcomp.CreateEffectGroup()?, self.dcomp.CreateAnimation()?);
            const SECONDS: f64 = 0.09;
            a.AddCubic(0.0, 0.0, 1.0 / SECONDS as f32, 0.0, 0.0)?;
            a.End(SECONDS, 1.0)?;
            effect.SetOpacity(&a)?;
            visual.SetEffect(&effect)?;
            target.SetRoot(&visual)?;
            Ok(Popup { _target: target, surface: Surface { visual, content: None } })
        }
    }

    pub fn paint_popup(
        &mut self,
        p: &mut Popup,
        size: (u32, u32),
        scale: f32,
        draw: impl FnOnce(&ID2D1DeviceContext, &IDWriteFactory) -> Result<()>,
    ) -> Result<()> {
        p.surface.paint(&self.dcomp, &self.dwrite, size, scale, draw)?;
        self.commit();
        Ok(())
    }

    /// Fades the toolbar. The animation runs inside Windows' compositor, not in this process.
    pub fn fade_bar(&mut self, to: f32) {
        if self.bar_opacity == to {
            return;
        }
        let from = std::mem::replace(&mut self.bar_opacity, to);
        const SECONDS: f64 = 0.14;
        unsafe {
            let animate = || -> Result<()> {
                let a = self.dcomp.CreateAnimation()?;
                a.AddCubic(0.0, from, (to - from) / SECONDS as f32, 0.0, 0.0)?;
                a.End(SECONDS, to)?;
                self.bar_effect.SetOpacity(&a)
            };
            if animate().is_err() {
                let _ = self.bar_effect.SetOpacity2(to);
            }
        }
        self.commit();
    }

    /// Places the video layer. `video` is the video size this layout was computed for.
    pub fn place_video(&mut self, pos: (i32, i32), size: (u32, u32), radius: f32, video: (u32, u32)) -> Result<()> {
        unsafe {
            self.video_visual.SetOffsetX2(pos.0 as f32)?;
            self.video_visual.SetOffsetY2(pos.1 as f32)?;
        }
        self.radius = radius;
        self.laid_out_for = video;
        if self.out_size != size {
            self.rtv = None;
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.swapchain.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            }
            self.out_size = size;
        }
        self.draw_video()
    }

    /// While a message covers the video, new pictures are kept but not drawn.
    pub fn show_video(&mut self, show: bool) -> Result<()> {
        if self.video_shown == show {
            return Ok(());
        }
        self.video_shown = show;
        let drawn = self.draw_video(); // the newest picture, before it comes into sight
        unsafe {
            let _ = if show { self.video_visual.SetContent(&self.swapchain) } else { self.video_visual.SetContent(None) };
        }
        self.commit();
        drawn
    }

    /// Forgets the last picture, once a phone has disconnected.
    pub fn clear_video(&mut self) {
        self.picture = None;
        self.video_size = (0, 0);
    }

    /// Announces the size of the frames that follow. Drawing waits until the window matches it.
    pub fn begin_video(&mut self, size: (u32, u32)) {
        self.video_size = size;
        if let Some(p) = &mut self.picture {
            p.filled = false;
        }
    }

    pub fn set_color(&mut self, color: ColorInfo) {
        self.color = color;
    }

    fn picture_for(&mut self, w: u32, h: u32) -> Result<&mut Picture> {
        if self.picture.as_ref().is_none_or(|p| p.size != (w, h)) {
            unsafe {
                let mut texture = None;
                self.device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: w,
                        Height: h,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_NV12,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut texture),
                )?;
                let texture = texture.unwrap();
                let view = |format| -> Result<ID3D11ShaderResourceView> {
                    let mut v = None;
                    self.device.CreateShaderResourceView(
                        &texture,
                        Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                            Format: format,
                            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
                            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                                Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
                            },
                        }),
                        Some(&mut v),
                    )?;
                    Ok(v.unwrap())
                };
                let (y, uv) = (view(DXGI_FORMAT_R8_UNORM)?, view(DXGI_FORMAT_R8G8_UNORM)?);
                self.picture = Some(Picture { texture, y, uv, size: (w, h), filled: false });
            }
        }
        Ok(self.picture.as_mut().unwrap())
    }

    /// Shows a frame that the hardware decoder left in GPU memory.
    pub fn frame_from_gpu(&mut self, texture: &ID3D11Texture2D, slice: u32) -> Result<()> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut d);
            let ctx = self.ctx.clone();
            let p = self.picture_for(d.Width, d.Height)?;
            ctx.CopySubresourceRegion(&p.texture, 0, 0, 0, 0, texture, slice * d.MipLevels, None);
            p.filled = true;
        }
        self.draw_video()
    }

    /// Shows a frame decoded on the CPU, for PCs without a usable hardware decoder.
    pub fn frame_from_memory(&mut self, nv12: &[u8], w: u32, h: u32, stride: u32) -> Result<()> {
        if stride < w || (nv12.len() as u64) < stride as u64 * h as u64 * 3 / 2 {
            return Ok(());
        }
        unsafe {
            let ctx = self.ctx.clone();
            let p = self.picture_for(w, h)?;
            ctx.UpdateSubresource(&p.texture, 0, None, nv12.as_ptr() as _, stride, 0);
            p.filled = true;
        }
        self.draw_video()
    }

    fn draw_video(&mut self) -> Result<()> {
        let Some(p) = &self.picture else { return Ok(()) };
        if self.paused || !self.video_shown || !p.filled || self.laid_out_for != self.video_size {
            return Ok(());
        }
        let (tw, th) = (p.size.0 as f32, p.size.1 as f32);
        let (vw, vh) = (self.video_size.0 as f32, self.video_size.1 as f32);
        let (ow, oh) = (self.out_size.0 as f32, self.out_size.1 as f32);
        let spread = |src: f32, out: f32| ((src / out - 1.0) * 0.5).clamp(0.0, 1.0);
        let params = Params {
            out_size: [ow, oh],
            uv_max: [(vw / tw).min(1.0), (vh / th).min(1.0)],
            half_texel: [0.5 / tw, 0.5 / th],
            tap: [spread(vw, ow) / tw, spread(vh, oh) / th],
            rows: yuv_rows(self.color),
            radius: self.radius,
            pad: [0.0; 3],
        };
        unsafe {
            if self.rtv.is_none() {
                let back: ID3D11Texture2D = self.swapchain.GetBuffer(0)?;
                self.device.CreateRenderTargetView(&back, None, Some(&mut self.rtv))?;
            }
            let c = &self.ctx;
            c.UpdateSubresource(&self.params, 0, None, &params as *const _ as _, 0, 0);
            c.OMSetRenderTargets(Some(std::slice::from_ref(&self.rtv)), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.RSSetState(None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: ow, Height: oh, MaxDepth: 1.0, ..Default::default() }]));
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.GSSetShader(None, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(p.y.clone()), Some(p.uv.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.Draw(3, 0);
            // Interval 0 hands the frame to the compositor at once and replaces any older frame
            // still waiting, so the picture is always the newest one.
            self.swapchain.Present(0, DXGI_PRESENT(0)).ok()
        }
    }
}

/// Conversion rows for (Y, U, V, 1) samples in 0..1.
fn yuv_rows(c: ColorInfo) -> [[f32; 4]; 3] {
    let (kr, kb) = if c.bt709 { (0.2126f32, 0.0722f32) } else { (0.299, 0.114) };
    let kg = 1.0 - kr - kb;
    let (ys, cs, y0) = if c.full_range { (1.0, 1.0, 0.0) } else { (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0) };
    let mid = 128.0 / 255.0;
    let row = |u: f32, v: f32| [ys, u * cs, v * cs, -ys * y0 - (u + v) * cs * mid];
    [row(0.0, 2.0 * (1.0 - kr)), row(-2.0 * (1.0 - kb) * kb / kg, -2.0 * (1.0 - kr) * kr / kg), row(2.0 * (1.0 - kb), 0.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(c: ColorInfo, y: f32, u: f32, v: f32) -> [i32; 3] {
        yuv_rows(c).map(|r| ((r[0] * y + r[1] * u + r[2] * v) / 255.0 * 255.0 + r[3] * 255.0).round() as i32)
    }

    #[test]
    fn reference_colours() {
        for bt709 in [true, false] {
            let c = ColorInfo { bt709, full_range: false };
            assert_eq!(convert(c, 16.0, 128.0, 128.0), [0, 0, 0]);
            assert_eq!(convert(c, 235.0, 128.0, 128.0), [255, 255, 255]);
        }
        // Pure red in BT.709 limited range is (63, 102, 240).
        let red = convert(ColorInfo { bt709: true, full_range: false }, 63.0, 102.0, 240.0);
        assert!((red[0] - 255).abs() <= 2 && red[1].abs() <= 2 && red[2].abs() <= 2, "{red:?}");
        assert_eq!(convert(ColorInfo { bt709: false, full_range: true }, 255.0, 128.0, 128.0), [255, 255, 255]);
    }
}
