//! Makes the picture of the phone as small as the window shows it. Direct2D first turns the whole picture into
//! colours and then shrinks it. Here only the pixels that are needed get a colour, with a kernel as sharp as its best.
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_BUFFER, D3D_SRV_DIMENSION_TEXTURE2D, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::core::{Error, Interface, PCSTR, Result, s};

use super::paint::Kit;
use crate::media::video::Picture;

const SHADERS: &str = r"
Texture2D<float4> light : register(t0);
Texture2D<float4> colour : register(t1);
// What every pixel is made of: a place and its share, twice. One place lies between two pixels and brings both.
Buffer<float4> places : register(t2);
Buffer<float4> colour_places : register(t3);
SamplerState smooth : register(s0);
cbuffer About : register(b0) { int count, colour_count; float unit, black; float gain, colour_gain, rv, gu; float gv, bu, step, nothing; };

float4 corner(uint id : SV_VertexID) : SV_Position {
    float2 at = float2((id << 1) & 2, id & 2);
    return float4(at.x * 2 - 1, 1 - at.y * 2, 0, 1);
}

float4 rows(float4 place : SV_Position) : SV_Target {
    int from = (int)place.x * count;
    float y = place.y * step;
    float4 sum = 0;
    [loop] for (int n = 0; n < count; n++) {
        float4 two = places.Load(from + n);
        sum += two.y * light.SampleLevel(smooth, float2(two.x, y), 0) + two.w * light.SampleLevel(smooth, float2(two.z, y), 0);
    }
    return sum;
}

float4 columns(float4 place : SV_Position) : SV_Target {
    int from = (int)place.y * count, n;
    float x = place.x * step, y = 0;
    [loop] for (n = 0; n < count; n++) {
        float4 two = places.Load(from + n);
        y += two.y * light.SampleLevel(smooth, float2(x, two.x), 0).r + two.w * light.SampleLevel(smooth, float2(x, two.z), 0).r;
    }
    float2 c = 0;
    from = (int)place.y * colour_count;
    [loop] for (n = 0; n < colour_count; n++) {
        float4 two = colour_places.Load(from + n);
        c += two.y * colour.SampleLevel(smooth, float2(x, two.x), 0).rg + two.w * colour.SampleLevel(smooth, float2(x, two.z), 0).rg;
    }
    y = (y * unit - black) * gain;
    c = (c * unit - 128) * colour_gain;
    return float4(saturate(float3(y + rv * c.y, y + gu * c.x + gv * c.y, y + bu * c.x)), 1);
}
";
#[derive(Clone, Copy, PartialEq)]
struct Key {
    crop: (u32, u32),
    size: (u32, u32),
    /// The size of the texture, which may be larger.
    whole: (u32, u32),
    format: DXGI_FORMAT,
    full_range: bool,
    matrix: i32,
}

struct Pass {
    target: ID3D11RenderTargetView,
    size: (u32, u32),
    about: ID3D11Buffer,
    shares: ID3D11ShaderResourceView,
    colour_shares: Option<ID3D11ShaderResourceView>,
}

struct Plan {
    key: Key,
    light: (Pass, ID3D11ShaderResourceView),
    colour: (Pass, ID3D11ShaderResourceView),
    last: Pass,
    image: ID2D1Bitmap1,
}

struct Shaders {
    corner: ID3D11VertexShader,
    rows: ID3D11PixelShader,
    columns: ID3D11PixelShader,
    smooth: ID3D11SamplerState,
}

#[derive(Default)]
pub struct Shrinker {
    shaders: Option<Shaders>,
    plan: Option<Plan>,
    /// The card cannot do it, Direct2D has to.
    given_up: bool,
}

impl Shrinker {
    /// The picture in this size and not turned, None when Direct2D has to do it.
    pub fn run(&mut self, kit: &Kit, picture: &Picture, size: (u32, u32)) -> Option<ID2D1Bitmap1> {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        unsafe { picture.texture.GetDesc(&mut about) };
        let key = Key {
            crop: picture.crop, size, whole: (about.Width, about.Height), format: about.Format, full_range: picture.full_range, matrix: picture.matrix,
        };
        let fits = |have: u32, want: u32| want >= 16 && want <= have && have <= want * 12;
        if self.given_up || !fits(key.crop.0, size.0) || !fits(key.crop.1, size.1) || matches!(key.matrix, 9 | 10)
            || !matches!(key.format, DXGI_FORMAT_NV12 | DXGI_FORMAT_P010) {
            return None;
        }
        match self.draw(kit, picture, key) {
            Ok(image) => Some(image),
            Err(error) => {
                crate::log!("window", "the picture is made smaller by Direct2D: {:08x}", error.code().0);
                self.given_up = true;
                None
            }
        }
    }

    fn draw(&mut self, kit: &Kit, picture: &Picture, key: Key) -> Result<ID2D1Bitmap1> {
        let (device, context) = (&kit.graphics.device, &kit.graphics.context);
        if self.shaders.is_none() {
            self.shaders = Some(Shaders::new(device)?);
        }
        if self.plan.as_ref().is_none_or(|plan| plan.key != key) {
            self.plan = None;
            self.plan = Some(Plan::new(kit, key)?);
        }
        let (Some(shaders), Some(plan)) = (&self.shaders, &self.plan) else { return Err(Error::empty()) };
        let (one, two) = if key.format == DXGI_FORMAT_NV12 { (DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM) }
            else { (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM) };
        let (light, colour) = (view(device, &picture.texture, one)?, view(device, &picture.texture, two)?);
        unsafe {
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&shaders.corner, None);
            context.PSSetSamplers(0, Some(&[Some(shaders.smooth.clone())]));
        }
        let pass = |pass: &Pass, shader: &ID3D11PixelShader, light: &ID3D11ShaderResourceView, colour: Option<&ID3D11ShaderResourceView>| unsafe {
            context.PSSetShaderResources(0, Some(&[None, None, None, None]));
            context.OMSetRenderTargets(Some(&[Some(pass.target.clone())]), None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: pass.size.0 as f32, Height: pass.size.1 as f32, MaxDepth: 1.0, ..Default::default()
            }]));
            context.PSSetShader(shader, None);
            context.PSSetConstantBuffers(0, Some(&[Some(pass.about.clone())]));
            context.PSSetShaderResources(0, Some(&[Some(light.clone()), colour.cloned(), Some(pass.shares.clone()),
                                                   pass.colour_shares.clone()]));
            context.Draw(3, 0);
        };
        pass(&plan.light.0, &shaders.rows, &light, None);
        pass(&plan.colour.0, &shaders.rows, &colour, None);
        pass(&plan.last, &shaders.columns, &plan.light.1, Some(&plan.colour.1));
        unsafe {
            context.PSSetShaderResources(0, Some(&[None, None, None, None]));
            context.OMSetRenderTargets(None, None);
        }
        Ok(plan.image.clone())
    }
}

impl Shaders {
    fn new(device: &ID3D11Device) -> Result<Shaders> {
        let build = |entry: PCSTR, target: PCSTR| -> Result<ID3DBlob> {
            let mut code = None;
            unsafe {
                D3DCompile(SHADERS.as_ptr() as *const _, SHADERS.len(), None, None, None, entry, target,
                    D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, None)?;
            }
            code.ok_or_else(Error::empty)
        };
        let bytes = |blob: &ID3DBlob| unsafe {
            std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()).to_vec()
        };
        let (mut corner, mut rows, mut columns, mut smooth) = (None, None, None, None);
        let between = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, ComparisonFunc: D3D11_COMPARISON_NEVER, MaxLOD: f32::MAX, ..Default::default()
        };
        unsafe {
            device.CreateVertexShader(&bytes(&build(s!("corner"), s!("vs_4_0"))?), None, Some(&mut corner))?;
            device.CreatePixelShader(&bytes(&build(s!("rows"), s!("ps_4_0"))?), None, Some(&mut rows))?;
            device.CreatePixelShader(&bytes(&build(s!("columns"), s!("ps_4_0"))?), None, Some(&mut columns))?;
            device.CreateSamplerState(&between, Some(&mut smooth))?;
        }
        match (corner, rows, columns, smooth) {
            (Some(corner), Some(rows), Some(columns), Some(smooth)) => Ok(Shaders { corner, rows, columns, smooth }),
            _ => Err(Error::empty()),
        }
    }
}

impl Plan {
    fn new(kit: &Kit, key: Key) -> Result<Plan> {
        let device = &kit.graphics.device;
        let ((cw, ch), (w, h)) = (key.crop, key.size);
        let half = (cw.div_ceil(2), ch.div_ceil(2));
        // Of the colours there is one pixel for four: beside the left ones, between the upper and the lower ones.
        let across = places(shares(cw, w, 1.0, 0.0, cw), key.whole.0);
        let colour_across = places(shares(cw, w, 0.5, 0.0, half.0), key.whole.0.div_ceil(2));
        let (down, colour_down) = (places(shares(ch, h, 1.0, 0.0, ch), ch), places(shares(ch, h, 0.5, -0.25, half.1), half.1));
        let (kr, kb) = if matches!(key.matrix, 5 | 6) { (0.299, 0.114) } else { (0.2126, 0.0722) };
        let kg = 1.0 - kr - kb;
        let (black, gain, colour_gain) = if key.full_range { (0.0, 1.0 / 255.0, 1.0 / 255.0) } else { (16.0, 1.0 / 219.0, 1.0 / 224.0) };
        let unit = if key.format == DXGI_FORMAT_NV12 { 255.0 } else { 65535.0 / 256.0 };
        let about = |count: i32, colour_count: i32, across: u32| {
            constants(device, &[f32::from_bits(count as u32), f32::from_bits(colour_count as u32), unit, black, gain, colour_gain,
                2.0 * (1.0 - kr), -2.0 * kb * (1.0 - kb) / kg, -2.0 * kr * (1.0 - kr) / kg, 2.0 * (1.0 - kb), 1.0 / across as f32, 0.0])
        };
        let middle = |size: (u32, u32), high: u32, format, (list, count): &(Vec<f32>, i32)| -> Result<(Pass, ID3D11ShaderResourceView)> {
            let texture = texture(device, size, format)?;
            Ok((Pass { target: target(device, &texture)?, size, about: about(*count, 0, high)?, shares: numbers(device, list)?, colour_shares: None },
                view(device, &texture, format)?))
        };
        let last = texture(device, (w, h), DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let look = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, ..Default::default()
        };
        Ok(Plan {
            key,
            light: middle((w, ch), key.whole.1, DXGI_FORMAT_R16_FLOAT, &across)?,
            colour: middle((w, half.1), key.whole.1.div_ceil(2), DXGI_FORMAT_R16G16_FLOAT, &colour_across)?,
            last: Pass {
                target: target(device, &last)?, size: (w, h), about: about(down.1, colour_down.1, w)?,
                shares: numbers(device, &down.0)?, colour_shares: Some(numbers(device, &colour_down.0)?),
            },
            image: unsafe { kit.dc.CreateBitmapFromDxgiSurface(&last.cast::<IDXGISurface>()?, Some(&look))? },
        })
    }
}

/// A cubic kernel, a little sharper than the one of Catmull and Rom, which has -0.5.
fn kernel(x: f32) -> f32 {
    const A: f32 = -0.6;
    let x = x.abs();
    if x < 1.0 {
        ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0
    } else if x < 2.0 {
        (((x - 5.0) * x + 8.0) * x - 4.0) * A
    } else {
        0.0
    }
}

/// How much every pixel of a line gives to each one of the smaller line, and how many pixels give something. A plane
/// may have fewer pixels than the picture and lie beside them.
fn shares(from: u32, to: u32, density: f32, shift: f32, have: u32) -> (Vec<f32>, i32) {
    let step = from as f32 / to as f32 * density;
    // A plane with less detail than the smaller line still needs a whole kernel.
    let wide = step.max(1.0);
    let taps = ((4.0 * wide).ceil() as i32 + 1).min(have as i32);
    let mut list = Vec::with_capacity((taps as usize + 1) * to as usize);
    for i in 0..to {
        let centre = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5) * density + shift;
        let first = (centre - 2.0 * wide).ceil() as i32;
        let start = first.clamp(0, have as i32 - taps);
        let mut line = vec![0f32; taps as usize];
        for x in first..=(centre + 2.0 * wide).floor() as i32 {
            // Beyond the edge the last pixel goes on.
            line[(x.clamp(0, have as i32 - 1) - start).clamp(0, taps - 1) as usize] += kernel((x as f32 - centre) / wide);
        }
        let sum: f32 = line.iter().sum();
        list.push(start as f32);
        list.extend(line.iter().map(|v| v / sum));
    }
    (list, taps)
}

/// Joins neighbours of the same sign: the card reads both at once when it looks between them. In parts of the plane,
/// with the number of pairs for one pixel.
fn places((list, taps): (Vec<f32>, i32), whole: u32) -> (Vec<f32>, i32) {
    let lines: Vec<Vec<[f32; 2]>> = list.chunks_exact(taps as usize + 1).map(|line| {
        let (start, shares) = (line[0], &line[1..]);
        let (mut out, mut n) = (Vec::new(), 0);
        while n < shares.len() {
            let (a, b) = (shares[n], shares.get(n + 1).copied().unwrap_or(0.0));
            let both = a * b > 0.0;
            if a != 0.0 {
                let between = if both { b / (a + b) } else { 0.0 };
                out.push([(start + n as f32 + 0.5 + between) / whole as f32, if both { a + b } else { a }]);
            }
            n += if both { 2 } else { 1 };
        }
        out
    }).collect();
    let pairs = lines.iter().map(|line| line.len().div_ceil(2)).max().unwrap_or(1).max(1);
    let mut all = Vec::with_capacity(lines.len() * pairs * 4);
    for line in &lines {
        all.extend((0..pairs * 2).flat_map(|n| line.get(n).copied().unwrap_or([0.5, 0.0])));
    }
    (all, pairs as i32)
}

fn texture(device: &ID3D11Device, (width, height): (u32, u32), format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
    let about = D3D11_TEXTURE2D_DESC {
        Width: width, Height: height, MipLevels: 1, ArraySize: 1, Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, CPUAccessFlags: 0, MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&about, None, Some(&mut texture))? };
    texture.ok_or_else(Error::empty)
}

fn target(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
    let mut target = None;
    unsafe { device.CreateRenderTargetView(texture, None, Some(&mut target))? };
    target.ok_or_else(Error::empty)
}

/// One plane of a picture, chosen by the format.
fn view(device: &ID3D11Device, texture: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<ID3D11ShaderResourceView> {
    let about = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format, ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } },
    };
    let mut view = None;
    unsafe { device.CreateShaderResourceView(texture, Some(&about), Some(&mut view))? };
    view.ok_or_else(Error::empty)
}

fn fixed(device: &ID3D11Device, list: &[f32], bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
    let about = D3D11_BUFFER_DESC {
        ByteWidth: size_of_val(list) as u32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: bind.0 as u32, ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: list.as_ptr() as *const _, ..Default::default() };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&about, Some(&data), Some(&mut buffer))? };
    buffer.ok_or_else(Error::empty)
}

fn constants(device: &ID3D11Device, list: &[f32; 12]) -> Result<ID3D11Buffer> {
    fixed(device, list, D3D11_BIND_CONSTANT_BUFFER)
}

fn numbers(device: &ID3D11Device, list: &[f32]) -> Result<ID3D11ShaderResourceView> {
    let buffer = fixed(device, list, D3D11_BIND_SHADER_RESOURCE)?;
    let about = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32G32B32A32_FLOAT, ViewDimension: D3D_SRV_DIMENSION_BUFFER,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D11_BUFFER_SRV {
                Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 }, Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: list.len() as u32 / 4 },
            },
        },
    };
    let mut view = None;
    unsafe { device.CreateShaderResourceView(&buffer, Some(&about), Some(&mut view))? };
    view.ok_or_else(Error::empty)
}
