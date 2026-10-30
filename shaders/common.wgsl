// common.wgsl: what every module shares. Mirrors crates/dither-algo-fx/src/pixel.rs,
// temporal.rs and dither_base::hash. Imported by every other module (see README.md); declares no
// bindings, and the one vertex entry point all passes draw with.

// ---- The full-screen pass -------------------------------------------------------------------

struct VertexOut {
    @builtin(position) position: vec4<f32>,
}

// One triangle that covers the target: draw 3 vertices with no buffers.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOut;
    out.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    return out;
}

// The pixel a fragment shades: its centre is at (x + 0.5, y + 0.5).
fn pixel_of(position: vec4<f32>) -> vec2<u32> {
    return vec2<u32>(position.xy);
}

// ---- Loads ------------------------------------------------------------------------------------

// The texel at p, clamped to the edges: Rgba::load.
fn load(t: texture_2d<f32>, p: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(t));
    return textureLoad(t, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
}

fn load_u(t: texture_2d<f32>, p: vec2<u32>) -> vec4<f32> {
    return load(t, vec2<i32>(p));
}

// Bilinear interpolation with pixel centres on whole numbers: Rgba::bilinear. Done by hand
// rather than with a sampler so it is the same arithmetic as the CPU.
fn bilinear(t: texture_2d<f32>, p: vec2<f32>) -> vec4<f32> {
    let p0 = floor(p);
    let f = p - p0;
    let i = vec2<i32>(p0);
    let top = lerp4(load(t, i), load(t, i + vec2<i32>(1, 0)), f.x);
    let bottom = lerp4(load(t, i + vec2<i32>(0, 1)), load(t, i + vec2<i32>(1, 1)), f.x);
    return lerp4(top, bottom, f.y);
}

// ---- Arithmetic -------------------------------------------------------------------------------

// a·(1 − t) + b·t, exact at both ends (WGSL's mix leaves the formula open).
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    return a * (1.0 - t) + b * t;
}

fn lerp3(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    return a * (1.0 - t) + b * t;
}

fn lerp4(a: vec4<f32>, b: vec4<f32>, t: f32) -> vec4<f32> {
    return a * (1.0 - t) + b * t;
}

fn smooth01(t: f32) -> f32 {
    let u = clamp(t, 0.0, 1.0);
    return u * u * (3.0 - 2.0 * u);
}

fn luminance(c: vec3<f32>) -> f32 {
    return 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
}

// Half away from zero, as floor(|v| + 0.5) with v's sign: pixel::round. WGSL's round goes to even.
fn round_away(v: f32) -> f32 {
    return sign(v) * floor(abs(v) + 0.5);
}

// −1..1 across each axis at pixel centres.
fn centred(p: vec2<u32>, size: vec2<u32>) -> vec2<f32> {
    return (vec2<f32>(p) + vec2<f32>(0.5)) / vec2<f32>(size) * 2.0 - vec2<f32>(1.0);
}

// ---- Frames before: temporal.rs ------------------------------------------------------------

// Phosphor persistence: the brighter of the new frame and the previous output times decay.
fn persist_px(c: vec4<f32>, previous: vec4<f32>, decay: f32) -> vec4<f32> {
    return vec4<f32>(max(c.rgb, previous.rgb * decay), c.a);
}

// Response lag: the previous output pulls the new frame back by amount.
fn ghost_px(c: vec4<f32>, previous: vec4<f32>, amount: f32) -> vec4<f32> {
    return vec4<f32>(lerp3(c.rgb, previous.rgb, amount), c.a);
}

// ---- sRGB -------------------------------------------------------------------------------------

fn linear_to_srgb(v: f32) -> f32 {
    let a = abs(v);
    var e: f32;
    if a <= 0.0031308 {
        e = a * 12.92;
    } else {
        e = 1.055 * pow(a, 1.0 / 2.4) - 0.055;
    }
    return select(e, -e, v < 0.0);
}

fn srgb_to_linear(v: f32) -> f32 {
    let a = abs(v);
    var l: f32;
    if a <= 0.04045 {
        l = a / 12.92;
    } else {
        l = pow((a + 0.055) / 1.055, 2.4);
    }
    return select(l, -l, v < 0.0);
}

// ---- Counter-based hashing: dither_base::hash on pairs of 32-bit words ------------------------
//
// A u64 travels as vec2<u32>(low, high). WGSL has no 64-bit integers, so products are built from
// 16-bit halves; every operation wraps like Rust's wrapping arithmetic.

// The full 64-bit product of two u32.
fn mul_wide(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xffffu) + (p10 & 0xffffu);
    let lo = (p00 & 0xffffu) | (mid << 16u);
    let hi = p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u);
    return vec2<u32>(lo, hi);
}

// a · b mod 2^64.
fn mul64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let p = mul_wide(a.x, b.x);
    return vec2<u32>(p.x, p.y + a.x * b.y + a.y * b.x);
}

// z ^ (z >> n) for 0 < n < 32.
fn xorshift64(z: vec2<u32>, n: u32) -> vec2<u32> {
    let shifted = vec2<u32>((z.x >> n) | (z.y << (32u - n)), z.y >> n);
    return z ^ shifted;
}

// The SplitMix64 finalizer: hash::mix64.
fn mix64(v: vec2<u32>) -> vec2<u32> {
    var z = mul64(xorshift64(v, 30u), vec2<u32>(0x1ce4e5b9u, 0xbf58476du));
    z = mul64(xorshift64(z, 27u), vec2<u32>(0x133111ebu, 0x94d049bbu));
    return xorshift64(z, 31u);
}

// hash::derive.
fn derive(parent: vec2<u32>, salt: vec2<u32>) -> vec2<u32> {
    return mix64(parent ^ mix64(salt ^ vec2<u32>(0x7f4a7c15u, 0x9e3779b9u)));
}

fn derive_u(parent: vec2<u32>, salt: u32) -> vec2<u32> {
    return derive(parent, vec2<u32>(salt, 0u));
}

// hash::coord.
fn hash_coord(seed: vec2<u32>, x: u32, y: u32, frame: u32) -> vec2<u32> {
    return mix64(mix64(mix64(seed) ^ vec2<u32>(x, y)) ^ vec2<u32>(frame, 0u));
}

// hash::to_unit: the top 24 bits over 2^24.
fn hash_unit(h: vec2<u32>) -> f32 {
    return f32(h.y >> 8u) * (1.0 / 16777216.0);
}

// hash::to_u16.
fn hash_u16(h: vec2<u32>) -> u32 {
    return h.y >> 16u;
}

// pixel::noise.
fn noise(seed: vec2<u32>, x: u32, y: u32, frame: u32) -> f32 {
    return hash_unit(hash_coord(seed, x, y, frame));
}

// pixel::value_noise.
fn value_noise(seed: vec2<u32>, p: vec2<u32>, frame: u32, size: f32) -> f32 {
    let s = max(size, 1.0);
    let uv = vec2<f32>(p) / s;
    let uv0 = floor(uv);
    let fu = smooth01(uv.x - uv0.x);
    let fv = smooth01(uv.y - uv0.y);
    let i = vec2<u32>(uv0);
    let a = noise(seed, i.x, i.y, frame);
    let b = noise(seed, i.x + 1u, i.y, frame);
    let c = noise(seed, i.x, i.y + 1u, frame);
    let d = noise(seed, i.x + 1u, i.y + 1u, frame);
    return lerp(lerp(a, b, fu), lerp(c, d, fu), fv);
}
