//! The graphics card. The decoder and the windows share one device, so a picture never leaves it.
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;

#[derive(Clone)]
pub struct Graphics {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    /// Whether the card can decode video at all.
    pub video: bool,
    /// Whether pictures may be read where the decoder has put them. Windows does not promise that, so only for cards
    /// where it was tried. All others copy every picture first.
    pub direct: bool,
}

/// Intel and NVIDIA.
const TRIED: [u32; 2] = [0x8086, 0x10DE];

impl Graphics {
    pub fn new() -> windows::core::Result<Self> {
        let mut last = None;
        for (kind, video) in [(D3D_DRIVER_TYPE_HARDWARE, true), (D3D_DRIVER_TYPE_HARDWARE, false),
                              (D3D_DRIVER_TYPE_WARP, false)] {
            let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            if video {
                flags |= D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            }
            match Self::create(kind, flags) {
                Ok((device, context)) => {
                    let card = unsafe { device.cast::<IDXGIDevice>().and_then(|d| d.GetAdapter()).and_then(|card| card.GetDesc()) };
                    let level = unsafe { device.GetFeatureLevel() }.0;
                    let direct = video && level >= D3D_FEATURE_LEVEL_10_1.0 && card.as_ref().is_ok_and(|card| TRIED.contains(&card.VendorId));
                    let name = card.map(|card| String::from_utf16_lossy(&card.Description)).unwrap_or_default();
                    crate::log!("graphics", "{}, level {level:x}, video: {video}", name.trim_end_matches('\0'));
                    return Ok(Graphics { device, context, video, direct });
                }
                Err(error) => last = Some(error),
            }
        }
        Err(last.expect("three attempts were made"))
    }

    /// Waits until the card has done everything it was told.
    pub fn finish(&self) {
        let about = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
        let mut query = None;
        unsafe {
            if self.device.CreateQuery(&about, Some(&mut query)).is_err() {
                return;
            }
            let Some(query) = query else { return };
            self.context.End(&query);
            self.context.Flush();
            let limit = Instant::now() + Duration::from_millis(50);
            let mut done = 0i32;
            while done == 0 && Instant::now() < limit {
                if self.context.GetData(&query, Some(&mut done as *mut i32 as *mut _), size_of::<i32>() as u32, 0).is_err() {
                    return;
                }
                std::thread::yield_now();
            }
        }
    }

    fn create(kind: windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE, flags: D3D11_CREATE_DEVICE_FLAG)
        -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(None, kind, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION,
                Some(&mut device), None, Some(&mut context))?;
        }
        let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.unwrap(), context.unwrap());
        // The decoder has its own thread.
        unsafe {
            let _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        }
        Ok((device, context))
    }
}
