//! A transparent window that is drawn by the graphics card.
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1,
};
use windows::Win32::Graphics::Direct3D11::{ID3D11RenderTargetView, ID3D11Texture2D};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionAnimation, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, SystemParametersInfoW,
};
use windows::core::{BOOL, Interface, Result};

use super::motion;
use super::paint::{Kit, Painter};

pub struct Surface {
    pub hwnd: HWND,
    swap: IDXGISwapChain1,
    size: (u32, u32),
    target: Option<ID2D1Bitmap1>,
    /// The same picture for the card without Direct2D.
    plain: Option<ID3D11RenderTargetView>,
    device: IDCompositionDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
}

/// The picture for another size of the window. Nobody sees it yet.
pub struct Next {
    swap: IDXGISwapChain1,
    size: (u32, u32),
    target: ID2D1Bitmap1,
}

/// How long a window takes to come and to go, in seconds.
pub const COME: f32 = 0.2;
pub const LEAVE: f32 = 0.13;

impl Surface {
    pub fn new(kit: &Kit, hwnd: HWND) -> Result<Self> {
        let size = Self::window(hwnd);
        unsafe {
            let device: IDXGIDevice = kit.graphics.device.cast()?;
            let swap = Self::chain(&device, size)?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&device)?;
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            composition.Commit()?;
            Ok(Surface { hwnd, swap, size, target: None, plain: None, device: composition, _target: target, visual })
        }
    }

    fn chain(device: &IDXGIDevice, size: (u32, u32)) -> Result<IDXGISwapChain1> {
        let about = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0, Height: size.1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2, Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default()
        };
        unsafe {
            let factory: IDXGIFactory2 = device.GetAdapter()?.GetParent()?;
            factory.CreateSwapChainForComposition(device, &about, None)
        }
    }

    fn target(kit: &Kit, swap: &IDXGISwapChain1) -> Result<ID2D1Bitmap1> {
        let about = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        unsafe {
            let buffer: IDXGISurface = swap.GetBuffer(0)?;
            kit.dc.CreateBitmapFromDxgiSurface(&buffer, Some(&about))
        }
    }

    fn fill(kit: &Kit, target: &ID2D1Bitmap1, scale: f32, all: bool, draw: impl FnOnce(&Painter)) -> Result<()> {
        unsafe {
            kit.dc.SetTarget(target);
            kit.dc.SetDpi(96.0 * scale, 96.0 * scale);
            kit.dc.BeginDraw();
            if all {
                kit.dc.Clear(None);
            }
            draw(&Painter::new(kit));
            let result = kit.dc.EndDraw(None, None);
            kit.dc.SetTarget(None);
            result
        }
    }

    /// Draws the window in another size, while the old picture is still shown.
    pub fn prepare(&self, kit: &Kit, scale: f32, size: (u32, u32), draw: impl FnOnce(&Painter)) -> Result<Next> {
        let swap = Self::chain(&kit.graphics.device.cast()?, size)?;
        let target = Self::target(kit, &swap)?;
        Self::fill(kit, &target, scale, true, draw)?;
        unsafe { swap.Present(0, DXGI_PRESENT(0)) }.ok()?;
        kit.graphics.finish();
        Ok(Next { swap, size, target })
    }

    /// Shows what was prepared. The window is moved in between, right after Windows has drawn the screen: so its new
    /// place and its new picture are seen for the first time together, and nothing flickers.
    pub fn change(&mut self, next: Next, move_window: impl FnOnce()) -> Result<()> {
        unsafe {
            let _ = DwmFlush();
            move_window();
            self.visual.SetContent(&next.swap)?;
            self.device.Commit()?;
        }
        (self.swap, self.size, self.target, self.plain) = (next.swap, next.size, Some(next.target), None);
        Ok(())
    }

    /// The window grows out of this place, in pixels, and becomes visible. Windows does it without drawing it again.
    pub fn appear(&self, from: (f32, f32)) {
        if !motion::allowed() {
            // It may have gone away while movements were still allowed.
            let _ = unsafe { self.visual.SetEffect(None).and_then(|()| self.device.Commit()) };
        }
        self.animate((0.0, 1.0), (0.93, 1.0), from, COME);
    }

    /// The other way round. The window is still there, but nothing can be seen of it.
    pub fn leave(&self, to: (f32, f32)) {
        self.animate((1.0, 0.0), (1.0, 0.96), to, LEAVE);
    }

    fn animate(&self, light: (f32, f32), size: (f32, f32), centre: (f32, f32), time: f32) {
        if !motion::allowed() {
            return;
        }
        let curve = |(from, to): (f32, f32)| -> Result<IDCompositionAnimation> {
            let way = to - from;
            unsafe {
                let curve = self.device.CreateAnimation()?;
                curve.AddCubic(0.0, from, 3.0 * way / time, -3.0 * way / time.powi(2), way / time.powi(3))?;
                curve.End(time as f64, to)?;
                Ok(curve)
            }
        };
        // Without it the window is there at once.
        let _ = (|| unsafe {
            let (effect, scale) = (self.device.CreateEffectGroup()?, self.device.CreateScaleTransform()?);
            effect.SetOpacity(&curve(light)?)?;
            let size = curve(size)?;
            scale.SetCenterX2(centre.0)?;
            scale.SetCenterY2(centre.1)?;
            scale.SetScaleX(&size)?;
            scale.SetScaleY(&size)?;
            self.visual.SetEffect(&effect)?;
            self.visual.SetTransform(&scale)?;
            self.device.Commit()
        })();
    }

    fn window(hwnd: HWND) -> (u32, u32) {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut r) };
        ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
    }

    /// Draws the whole window, and waits for the screen when the next picture follows at once. An error means that the graphics card is gone and everything must be made anew.
    pub fn draw(&mut self, kit: &Kit, scale: f32, wait: bool, draw: impl FnOnce(&Painter)) -> Result<()> {
        self.draw_part(kit, scale, wait, None, draw)
    }

    /// The same for a part of the window. What is beside it must have been drawn the same way twice before, because two
    /// pictures take turns. Windows then puts only this part on the screen anew.
    pub fn draw_part(&mut self, kit: &Kit, scale: f32, wait: bool, part: Option<RECT>, draw: impl FnOnce(&Painter)) -> Result<()> {
        self.fill_window(kit, scale, part.is_none(), draw)?;
        self.put(wait, part)
    }

    /// Draws a part of the window where the card puts the picture of the phone there by itself. What Direct2D has to
    /// draw comes first.
    pub fn draw_straight(&mut self, kit: &Kit, scale: f32, part: RECT, draw: Option<impl FnOnce(&Painter)>,
                         straight: impl FnOnce(&ID3D11RenderTargetView) -> Result<()>) -> Result<()> {
        match draw {
            Some(draw) => self.fill_window(kit, scale, false, draw)?,
            None => self.fit(kit)?,
        }
        if self.plain.is_none() {
            let buffer: ID3D11Texture2D = unsafe { self.swap.GetBuffer(0)? };
            self.plain = Some(super::shrink::target(&kit.graphics.device, &buffer)?);
        }
        straight(self.plain.as_ref().expect("made above"))?;
        self.put(false, Some(part))
    }

    fn fill_window(&mut self, kit: &Kit, scale: f32, all: bool, draw: impl FnOnce(&Painter)) -> Result<()> {
        self.fit(kit)?;
        Self::fill(kit, self.target.as_ref().expect("made there"), scale, all, draw)
    }

    /// Brings the pictures to the size of the window.
    fn fit(&mut self, kit: &Kit) -> Result<()> {
        let size = Self::window(self.hwnd);
        if size != self.size {
            (self.target, self.plain) = (None, None);
            unsafe { self.swap.ResizeBuffers(0, size.0, size.1, Default::default(), Default::default())? };
            self.size = size;
        }
        if self.target.is_none() {
            self.target = Some(Self::target(kit, &self.swap)?);
        }
        Ok(())
    }

    fn put(&self, wait: bool, part: Option<RECT>) -> Result<()> {
        unsafe {
            match part {
                Some(mut part) => {
                    let about = DXGI_PRESENT_PARAMETERS { DirtyRectsCount: 1, pDirtyRects: &mut part, ..Default::default() };
                    self.swap.Present1(0, DXGI_PRESENT(0), &about).ok()?;
                }
                None => self.swap.Present(0, DXGI_PRESENT(0)).ok()?,
            }
            // Until Windows has shown it. Present itself does not wait for a window that is behind others.
            if wait && DwmFlush().is_err() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Ok(())
        }
    }
}

/// Waits until Windows has shown what was drawn.
pub fn shown() {
    let _ = unsafe { DwmFlush() };
}

/// Whether Windows shall show movements.
pub fn lively() -> bool {
    let mut on = BOOL(1);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut BOOL as *mut _), Default::default()) };
    on.as_bool()
}

/// Pixels per point.
pub fn scale(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0
}

pub fn place(hwnd: HWND, r: RECT) {
    unsafe {
        let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
