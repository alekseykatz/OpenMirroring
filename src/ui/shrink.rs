//! Makes the picture of the phone as small as the window shows it. Direct2D first turns the whole picture into
//! colours and then shrinks it. Here only the pixels that are needed get a colour, with a kernel as sharp as its best.
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_FEATURE_LEVEL_10_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SHADER_MACRO, D3D_SRV_DIMENSION_BUFFER, D3D_SRV_DIMENSION_TEXTURE2D,
    D3D_SRV_DIMENSION_TEXTURE2DARRAY, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Foundation::{E_FAIL, RECT};
use windows::core::{Error, Interface, PCSTR, Result, s};

use super::paint::Kit;
use crate::media::video::Picture;

const SHADERS: &str = r"
#ifdef LENT
// One picture of the decoder, seen as a list with a single entry.
Texture2DArray<float4> light : register(t0);
Texture2DArray<float4> colour : register(t1);
#define PLACE(x, y) float3(x, y, 0)
#define PIXEL(x, y) int4(x, y, 0, 0)
#else
Texture2D<float4> light : register(t0);
Texture2D<float4> colour : register(t1);
#define PLACE(x, y) float2(x, y)
#define PIXEL(x, y) int3(x, y, 0)
#endif
// What every line is made of: its first place, and then the shares of the places from there on, four together.
Buffer<float4> shares : register(t2);
// The same for the colours.
Buffer<float4> colour_shares : register(t3);
SamplerState smooth : register(s0);
cbuffer About : register(b0) { int count, colour_count; float unit, black; float gain, colour_gain, rv, gu; float gv, bu, across, down; int left, top; int2 nothing; };

float4 corner(uint id : SV_VertexID) : SV_Position {
    float2 at = float2((id << 1) & 2, id & 2);
    return float4(at.x * 2 - 1, 1 - at.y * 2, 0, 1);
}

// The four pixels around the point where they meet: lower left, lower right, upper right, upper left.
float4 four(float x, float y) {
#ifdef GATHER
    return light.Gather(smooth, PLACE(x * across, y * down));
#else
    int a = (int)x - 1, b = (int)y - 1;
    return float4(light.Load(PIXEL(a, b + 1)).r, light.Load(PIXEL(a + 1, b + 1)).r, light.Load(PIXEL(a + 1, b)).r, light.Load(PIXEL(a, b)).r);
#endif
}

// Four rows of the picture at once, one in every channel.
float4 rows(float4 place : SV_Position) : SV_Target {
    int from = (int)place.x * (count + 1);
    float x = shares.Load(from).x + 1, y = floor(place.y) * 4 + 1;
    float4 sum = 0;
    [loop] for (int n = 1; n <= count; n++) {
        float4 k = shares.Load(from + n);
        float4 a = four(x, y), b = four(x, y + 2), c = four(x + 2, y), d = four(x + 2, y + 2);
        sum += k.x * float4(a.wx, b.wx) + k.y * float4(a.zy, b.zy) + k.z * float4(c.wx, d.wx) + k.w * float4(c.zy, d.zy);
        x += 4;
    }
    return sum;
}

float4 both(float x, float y) {
    return float4(colour.SampleLevel(smooth, PLACE(x, y), 0).rg, colour.SampleLevel(smooth, PLACE(x, y + down), 0).rg);
}

// Two rows of the colours at once. Here a share belongs to a place, and one between two pixels brings both of them.
float4 colour_rows(float4 place : SV_Position) : SV_Target {
    int from = (int)place.x * colour_count;
    float y = (floor(place.y) * 2 + 0.5) * down;
    float4 sum = 0;
    [loop] for (int n = 0; n < colour_count; n++) {
        float4 two = colour_shares.Load(from + n);
        sum += two.y * both(two.x, y) + two.w * both(two.z, y);
    }
    return sum;
}

#ifndef LENT
float4 columns(float4 place : SV_Position) : SV_Target {
    int x = (int)place.x - left, high = (int)place.y - top, from = high * (count + 1), n;
    float2 first = shares.Load(from).xy;
    int at = (int)first.x - 1;
    float y = 0;
    [loop] for (n = 1; n <= count; n++) {
        y += dot(shares.Load(from + n), light.Load(int3(x, at + n, 0)));
    }
    float2 c = 0;
    from = high * (colour_count + 1);
    at = (int)first.y;
    [loop] for (n = 1; n <= colour_count; n++) {
        float4 k = colour_shares.Load(from + n);
        float4 a = colour.Load(int3(x, at, 0)), b = colour.Load(int3(x, at + 1, 0));
        c += k.x * a.xy + k.y * a.zw + k.z * b.xy + k.w * b.zw;
        at += 2;
    }
    y = (y * unit - black) * gain;
    c = (c * unit - 128) * colour_gain;
    return float4(saturate(float3(y + rv * c.y, y + gu * c.x + gv * c.y, y + bu * c.x)), 1);
}
#endif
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
    shares: Option<ID3D11ShaderResourceView>,
    colour_shares: Option<ID3D11ShaderResourceView>,
}

struct Plan {
    key: Key,
    light: (Pass, ID3D11ShaderResourceView),
    colour: (Pass, ID3D11ShaderResourceView),
    last: Pass,
    image: ID2D1Bitmap1,
    /// What the last step has to know, and the same for a place in the window.
    known: [f32; 16],
    moved: Option<((i32, i32), ID3D11Buffer)>,
}

struct Shaders {
    corner: ID3D11VertexShader,
    rows: ID3D11PixelShader,
    colour_rows: ID3D11PixelShader,
    columns: ID3D11PixelShader,
    /// The first two for a picture that the decoder has lent.
    lent: Option<(ID3D11PixelShader, ID3D11PixelShader)>,
    smooth: ID3D11SamplerState,
    /// Draws only inside of a rectangle.
    inside: ID3D11RasterizerState,
}

/// The lent pictures that are compared with a copy of them.
const COMPARED: [u32; 6] = [1, 2, 3, 30, 300, 3000];

#[derive(Default)]
pub struct Shrinker {
    shaders: Option<Shaders>,
    plan: Option<Plan>,
    /// The card cannot do it, Direct2D has to.
    given_up: bool,
    /// How many pictures were lent so far, and whether one of them was not what its copy is.
    lent: u32,
    pub refused: bool,
    /// Only some places of the last picture are in its texture so far.
    open: bool,
}

impl Shrinker {
    /// The last picture stays as it is, the next one gets a texture of its own.
    pub fn let_go(&mut self) {
        (self.plan, self.open) = (None, false);
    }

    /// The picture in this size and not turned, None when Direct2D has to do it. With places the image is only good in
    /// them: the rest goes straight into the window, or `complete` adds it.
    pub fn run(&mut self, kit: &Kit, picture: &Picture, size: (u32, u32), only: Option<&[RECT]>) -> Option<ID2D1Bitmap1> {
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
        if picture.loan.is_some() {
            if !self.refused {
                match self.borrow(kit, picture, key, only) {
                    Ok(image) => return Some(image),
                    Err(error) => {
                        crate::log!("window", "lent pictures are not good here, they are copied: {:08x}", error.code().0);
                        self.refused = true;
                    }
                }
            }
            return self.run(kit, &picture.settled(&kit.graphics)?, size, only);
        }
        match self.draw(kit, picture, key, only) {
            Ok(image) => Some(image),
            Err(error) => {
                crate::log!("window", "the picture is made smaller by Direct2D: {:08x}", error.code().0);
                self.given_up = true;
                None
            }
        }
    }

    /// Fills the image with what is missing in it.
    pub fn complete(&mut self, kit: &Kit) {
        if std::mem::take(&mut self.open) && let (Some(shaders), Some(plan)) = (&self.shaders, &self.plan) {
            let context = &kit.graphics.context;
            shaders.begin(context);
            shaders.last(context, plan, &plan.last.target, (0, 0), &plan.last.about, None);
            Shaders::end(context);
        }
    }

    /// Draws these parts of the last picture into the window, where it has its upper left corner in this place.
    pub fn straight(&mut self, kit: &Kit, window: &ID3D11RenderTargetView, place: (i32, i32), parts: &[RECT]) -> Result<()> {
        let (Some(shaders), Some(plan)) = (&self.shaders, &mut self.plan) else { return Err(Error::empty()) };
        if plan.moved.as_ref().is_none_or(|(have, _)| *have != place) {
            let mut known = plan.known;
            (known[12], known[13]) = (f32::from_bits(place.0 as u32), f32::from_bits(place.1 as u32));
            plan.moved = Some((place, constants(&kit.graphics.device, &known)?));
        }
        if let Some((_, about)) = &plan.moved {
            let context = &kit.graphics.context;
            shaders.begin(context);
            shaders.last(context, plan, window, place, about, Some(parts));
            Shaders::end(context);
        }
        Ok(())
    }

    /// Reads the picture where the decoder has it. A driver may do that wrongly without a word, so some of them are
    /// compared with their copies, pixel by pixel.
    fn borrow(&mut self, kit: &Kit, picture: &Picture, key: Key, only: Option<&[RECT]>) -> Result<ID2D1Bitmap1> {
        self.lent = self.lent.saturating_add(1);
        let compared = COMPARED.contains(&self.lent);
        let image = self.draw(kit, picture, key, only.filter(|_| !compared))?;
        if !compared {
            return Ok(image);
        }
        let own = picture.settled(&kit.graphics).ok_or_else(Error::empty)?;
        let (plan, whole) = (self.plan.take(), own.loan.as_ref().map_or(size_of(&own), |loan| loan.whole));
        let copy = self.draw(kit, &own, Key { whole, ..key }, None);
        self.plan = plan;
        let (a, b) = (kit.pixels(&image)?, kit.pixels(&copy?)?);
        // The places in the larger texture are rounded in another way.
        if a.data.iter().zip(&b.data).any(|(a, b)| a.abs_diff(*b) > 1) { Err(E_FAIL.into()) } else { Ok(image) }
    }

    fn draw(&mut self, kit: &Kit, picture: &Picture, key: Key, only: Option<&[RECT]>) -> Result<ID2D1Bitmap1> {
        let (device, context) = (&kit.graphics.device, &kit.graphics.context);
        let lent = picture.loan.as_ref().map(|loan| loan.slice);
        // Nearly every card reads four pixels at once.
        let four = unsafe { device.GetFeatureLevel() }.0 >= D3D_FEATURE_LEVEL_10_1.0;
        if self.shaders.is_none() {
            self.shaders = Some(Shaders::new(device, four)?);
        }
        if let Some(shaders) = self.shaders.as_mut().filter(|shaders| lent.is_some() && shaders.lent.is_none()) {
            shaders.lent = Some((pixel(device, s!("rows"), four, true)?, pixel(device, s!("colour_rows"), four, true)?));
        }
        if self.plan.as_ref().is_none_or(|plan| plan.key != key) {
            self.plan = None;
            self.plan = Some(Plan::new(kit, key)?);
        }
        let (Some(shaders), Some(plan)) = (&self.shaders, &self.plan) else { return Err(Error::empty()) };
        let (one, two) = if key.format == DXGI_FORMAT_NV12 { (DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM) }
            else { (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM) };
        let (light, colour) = (view(device, &picture.texture, one, lent)?, view(device, &picture.texture, two, lent)?);
        let (rows, colour_rows) = match &shaders.lent {
            Some((rows, colour_rows)) if lent.is_some() => (rows, colour_rows),
            _ => (&shaders.rows, &shaders.colour_rows),
        };
        shaders.begin(context);
        shaders.pass(context, &plan.light.0, rows, Some(&light), None);
        shaders.pass(context, &plan.colour.0, colour_rows, None, Some(&colour));
        shaders.last(context, plan, &plan.last.target, (0, 0), &plan.last.about, only);
        Shaders::end(context);
        self.open = only.is_some();
        Ok(plan.image.clone())
    }
}

fn size_of(picture: &Picture) -> (u32, u32) {
    let mut about = D3D11_TEXTURE2D_DESC::default();
    unsafe { picture.texture.GetDesc(&mut about) };
    (about.Width, about.Height)
}

fn build(entry: PCSTR, target: PCSTR, four: bool, lent: bool) -> Result<Vec<u8>> {
    let mut known: Vec<D3D_SHADER_MACRO> = [(four, s!("GATHER")), (lent, s!("LENT"))].into_iter()
        .filter(|(on, _)| *on).map(|(_, name)| D3D_SHADER_MACRO { Name: name, Definition: s!("1") }).collect();
    known.push(D3D_SHADER_MACRO::default());
    let mut code: Option<ID3DBlob> = None;
    unsafe {
        D3DCompile(SHADERS.as_ptr() as *const _, SHADERS.len(), None, Some(known.as_ptr()), None, entry, target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, None)?;
        let code = code.ok_or_else(Error::empty)?;
        Ok(std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()).to_vec())
    }
}

fn pixel(device: &ID3D11Device, entry: PCSTR, four: bool, lent: bool) -> Result<ID3D11PixelShader> {
    let mut shader = None;
    unsafe { device.CreatePixelShader(&build(entry, if four { s!("ps_4_1") } else { s!("ps_4_0") }, four, lent)?, None, Some(&mut shader))? };
    shader.ok_or_else(Error::empty)
}

impl Shaders {
    /// Direct2D uses the same card in between, so everything is set anew.
    fn begin(&self, context: &ID3D11DeviceContext) {
        unsafe {
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.corner, None);
            context.PSSetSamplers(0, Some(&[Some(self.smooth.clone())]));
        }
    }

    fn end(context: &ID3D11DeviceContext) {
        unsafe {
            context.PSSetShaderResources(0, Some(&[None, None, None, None]));
            context.OMSetRenderTargets(None, None);
        }
    }

    fn pass(&self, context: &ID3D11DeviceContext, pass: &Pass, shader: &ID3D11PixelShader, light: Option<&ID3D11ShaderResourceView>,
            colour: Option<&ID3D11ShaderResourceView>) {
        self.set(context, pass, shader, [light, colour], &pass.target, (0, 0), &pass.about);
        unsafe { context.Draw(3, 0) };
    }

    #[allow(clippy::too_many_arguments)]
    fn set(&self, context: &ID3D11DeviceContext, pass: &Pass, shader: &ID3D11PixelShader, from: [Option<&ID3D11ShaderResourceView>; 2],
           to: &ID3D11RenderTargetView, place: (i32, i32), about: &ID3D11Buffer) {
        unsafe {
            context.PSSetShaderResources(0, Some(&[None, None, None, None]));
            context.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: place.0 as f32, TopLeftY: place.1 as f32, Width: pass.size.0 as f32, Height: pass.size.1 as f32, MaxDepth: 1.0,
                ..Default::default()
            }]));
            context.PSSetShader(shader, None);
            context.PSSetConstantBuffers(0, Some(&[Some(about.clone())]));
            context.PSSetShaderResources(0, Some(&[from[0].cloned(), from[1].cloned(), pass.shares.clone(), pass.colour_shares.clone()]));
        }
    }

    /// The step that makes the colours, everywhere or only in some places of the target.
    fn last(&self, context: &ID3D11DeviceContext, plan: &Plan, to: &ID3D11RenderTargetView, place: (i32, i32), about: &ID3D11Buffer,
            parts: Option<&[RECT]>) {
        self.set(context, &plan.last, &self.columns, [Some(&plan.light.1), Some(&plan.colour.1)], to, place, about);
        unsafe {
            let Some(parts) = parts else { return context.Draw(3, 0) };
            context.RSSetState(&self.inside);
            for part in parts {
                context.RSSetScissorRects(Some(&[*part]));
                context.Draw(3, 0);
            }
            context.RSSetState(None);
        }
    }

    fn new(device: &ID3D11Device, four: bool) -> Result<Shaders> {
        let (mut corner, mut smooth, mut inside) = (None, None, None);
        let within = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ScissorEnable: true.into(), ..Default::default()
        };
        let between = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, ComparisonFunc: D3D11_COMPARISON_NEVER, MaxLOD: f32::MAX, ..Default::default()
        };
        unsafe {
            device.CreateVertexShader(&build(s!("corner"), s!("vs_4_0"), four, false)?, None, Some(&mut corner))?;
            device.CreateSamplerState(&between, Some(&mut smooth))?;
            device.CreateRasterizerState(&within, Some(&mut inside))?;
        }
        Ok(Shaders {
            corner: corner.ok_or_else(Error::empty)?, smooth: smooth.ok_or_else(Error::empty)?, lent: None,
            inside: inside.ok_or_else(Error::empty)?,
            rows: pixel(device, s!("rows"), four, false)?, colour_rows: pixel(device, s!("colour_rows"), four, false)?,
            columns: pixel(device, s!("columns"), four, false)?,
        })
    }
}

impl Plan {
    fn new(kit: &Kit, key: Key) -> Result<Plan> {
        let device = &kit.graphics.device;
        let ((cw, ch), (w, h)) = (key.crop, key.size);
        let half = (cw.div_ceil(2), ch.div_ceil(2));
        // Of the colours there is one pixel for four: beside the left ones, between the upper and the lower ones.
        let across = fours(shares(cw, w, 1.0, 0.0, cw), 1);
        let colour_across = places(shares(cw, w, 0.5, 0.0, half.0), key.whole.0.div_ceil(2));
        let (mut down, colour_down) = (fours(shares(ch, h, 1.0, 0.0, ch), 4), fours(shares(ch, h, 0.5, -0.25, half.1), 2));
        // Both first places of a line are read together.
        for (line, colour) in down.0.chunks_exact_mut(down.1 as usize * 4 + 4).zip(colour_down.0.chunks_exact(colour_down.1 as usize * 4 + 4)) {
            line[1] = colour[0];
        }
        let (kr, kb) = if matches!(key.matrix, 5 | 6) { (0.299, 0.114) } else { (0.2126, 0.0722) };
        let kg = 1.0 - kr - kb;
        let (black, gain, colour_gain) = if key.full_range { (0.0, 1.0 / 255.0, 1.0 / 255.0) } else { (16.0, 1.0 / 219.0, 1.0 / 224.0) };
        let unit = if key.format == DXGI_FORMAT_NV12 { 255.0 } else { 65535.0 / 256.0 };
        let known = |count: i32, colour_count: i32, (wide, high): (u32, u32)| {
            [f32::from_bits(count as u32), f32::from_bits(colour_count as u32), unit, black, gain, colour_gain,
                2.0 * (1.0 - kr), -2.0 * kb * (1.0 - kb) / kg, -2.0 * kr * (1.0 - kr) / kg, 2.0 * (1.0 - kb), 1.0 / wide as f32, 1.0 / high as f32,
                0.0, 0.0, 0.0, 0.0]
        };
        let about = |count: i32, colour_count: i32, whole: (u32, u32)| constants(device, &known(count, colour_count, whole));
        let middle = |size: (u32, u32), whole: (u32, u32), counts: (i32, i32), shares, colour_shares| -> Result<(Pass, ID3D11ShaderResourceView)> {
            let texture = texture(device, size, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
            Ok((Pass { target: target(device, &texture)?, size, about: about(counts.0, counts.1, whole)?, shares, colour_shares },
                view(device, &texture, DXGI_FORMAT_R16G16B16A16_FLOAT, None)?))
        };
        let last = texture(device, (w, h), DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let look = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, ..Default::default()
        };
        Ok(Plan {
            key,
            light: middle((w, ch.div_ceil(4)), key.whole, (across.1, 0), Some(numbers(device, &across.0)?), None)?,
            colour: middle((w, half.1.div_ceil(2)), (key.whole.0.div_ceil(2), key.whole.1.div_ceil(2)), (0, colour_across.1), None,
                Some(numbers(device, &colour_across.0)?))?,
            last: Pass {
                target: target(device, &last)?, size: (w, h), about: about(down.1, colour_down.1, (w, h))?,
                shares: Some(numbers(device, &down.0)?), colour_shares: Some(numbers(device, &colour_down.0)?),
            },
            image: unsafe { kit.dc.CreateBitmapFromDxgiSurface(&last.cast::<IDXGISurface>()?, Some(&look))? },
            known: known(down.1, colour_down.1, (w, h)), moved: None,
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

/// The shares of every line, four together, after its first place. So many pixels lie together in one of the texture,
/// and a line begins with a whole one. With the number of fours for a line.
fn fours((list, taps): (Vec<f32>, i32), together: usize) -> (Vec<f32>, i32) {
    let lines: Vec<(usize, Vec<f32>)> = list.chunks_exact(taps as usize + 1).map(|line| {
        let (start, shares) = (line[0] as usize, &line[1..]);
        let first = shares.iter().position(|v| *v != 0.0).unwrap_or(0);
        let last = shares.iter().rposition(|v| *v != 0.0).unwrap_or(0);
        let from = (start + first) / together;
        let before = std::iter::repeat_n(0.0, start + first - from * together);
        (from, before.chain(shares[first..=last].iter().copied()).collect())
    }).collect();
    let count = lines.iter().map(|(_, line)| line.len().div_ceil(4)).max().unwrap_or(1).max(1);
    let mut all = Vec::with_capacity(lines.len() * (count + 1) * 4);
    for (from, line) in &lines {
        all.extend([*from as f32, 0.0, 0.0, 0.0]);
        all.extend((0..count * 4).map(|n| line.get(n).copied().unwrap_or(0.0)));
    }
    (all, count as i32)
}

pub(super) fn texture(device: &ID3D11Device, (width, height): (u32, u32), format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
    let about = D3D11_TEXTURE2D_DESC {
        Width: width, Height: height, MipLevels: 1, ArraySize: 1, Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, CPUAccessFlags: 0, MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&about, None, Some(&mut texture))? };
    texture.ok_or_else(Error::empty)
}

pub(super) fn target(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
    let mut target = None;
    unsafe { device.CreateRenderTargetView(texture, None, Some(&mut target))? };
    target.ok_or_else(Error::empty)
}

/// One plane of a picture, chosen by the format. Of a texture with many pictures only one of them.
fn view(device: &ID3D11Device, texture: &ID3D11Texture2D, format: DXGI_FORMAT, slice: Option<u32>) -> Result<ID3D11ShaderResourceView> {
    let about = match slice {
        None => D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: format, ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } },
        },
        Some(slice) => D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: format, ViewDimension: D3D_SRV_DIMENSION_TEXTURE2DARRAY,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DArray: D3D11_TEX2D_ARRAY_SRV { MostDetailedMip: 0, MipLevels: 1, FirstArraySlice: slice, ArraySize: 1 },
            },
        },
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

fn constants(device: &ID3D11Device, list: &[f32; 16]) -> Result<ID3D11Buffer> {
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
