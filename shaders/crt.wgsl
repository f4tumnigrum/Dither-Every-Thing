// crt.wgsl: a cathode-ray tube. Mirrors crt.rs. Passes, each a full-screen draw:
//   fs_beam       src = the image                          -> beam
//   blur.wgsl     x then y, threshold = bloom_threshold     -> bloom   (only when bloom != 0)
//   fs_composite  src = beam, aux = bloom (any texture when bloom == 0)
//   fs_persist    src = composite, aux = previous output    (skip when persistence == 0 or no
//                                                            previous frame of the same size)
// import: common

const MASK_NONE: u32 = 0u;
const MASK_APERTURE_GRILLE: u32 = 1u;
const MASK_SLOT: u32 = 2u;
const MASK_SHADOW: u32 = 3u;

struct CrtParams {
    curvature: f32,
    convergence: vec2<f32>,
    scanlines: f32,
    scanline_period: f32,
    mask: u32,
    mask_strength: f32,
    mask_scale: u32,
    bloom: f32,
    bloom_radius: f32,
    bloom_threshold: f32,
    brightness: f32,
    vignette: f32,
    interference: f32,
    interference_period: f32,
    interference_speed: f32,
    noise: f32,
    persistence: f32,
    seed: vec2<u32>,
    frame: u32,
}

@group(0) @binding(0) var<uniform> params: CrtParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var aux: texture_2d<f32>;

@fragment
fn fs_beam(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let size = textureDimensions(src);
    let w = f32(size.x);
    let h = f32(size.y);
    let uv = centred(p, size);
    let sx = f32(p.x) + uv.x * uv.y * uv.y * params.curvature * w * 0.5;
    let sy = f32(p.y) + uv.y * uv.x * uv.x * params.curvature * h * 0.5;
    if sx < -0.5 || sx > w - 0.5 || sy < -0.5 || sy > h - 0.5 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let c = params.convergence;
    let green = bilinear(src, vec2<f32>(sx, sy));
    let red = bilinear(src, vec2<f32>(sx + c.x, sy + c.y)).r;
    let blue = bilinear(src, vec2<f32>(sx - c.x, sy - c.y)).b;
    return vec4<f32>(red, green.g, blue, green.a);
}

// The mask's transmission per channel at a pixel, before mask_strength: crt.rs mask_at.
fn mask_at(mask: u32, scale: u32, p: vec2<u32>) -> vec3<f32> {
    let m = p / vec2<u32>(max(scale, 1u));
    var lit = 0u;
    if mask == MASK_APERTURE_GRILLE {
        lit = m.x % 3u;
    } else if mask == MASK_SLOT {
        if (m.y + (m.x / 3u) % 2u * 2u) % 4u == 3u {
            return vec3<f32>(0.0);
        }
        lit = m.x % 3u;
    } else if mask == MASK_SHADOW {
        lit = (m.x + 3u * (m.y % 2u)) % 6u / 2u;
    } else {
        return vec3<f32>(1.0);
    }
    var out = vec3<f32>(0.0);
    out[lit] = 1.0;
    return out;
}

@fragment
fn fs_composite(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let c = load_u(src, p);
    var b = vec4<f32>(0.0);
    if params.bloom != 0.0 {
        b = load_u(aux, p);
    }
    let phase = fract(f32(p.y) / max(params.scanline_period, 1.0));
    let scan = 1.0 - params.scanlines * smooth01(abs(2.0 * phase - 1.0));
    let mask = mask_at(params.mask, params.mask_scale, p);

    let uv = centred(p, textureDimensions(src));
    let q = (uv.x * uv.x + uv.y * uv.y) * 0.5;
    let vignette = 1.0 - params.vignette * q * q;

    let roll = fract(f32(params.frame) * params.interference_speed);
    let hum_phase = fract(f32(p.y) / max(params.interference_period, 1.0) - roll);
    let hum = 1.0 + params.interference * (smooth01(1.0 - abs(2.0 * hum_phase - 1.0)) - 0.5);
    let snow = params.noise * (noise(params.seed, p.x, p.y, params.frame) - 0.5);

    let gain = params.brightness * vignette * hum;
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < 3u; i++) {
        let lit = c[i] * scan * lerp(1.0, mask[i], params.mask_strength) + params.bloom * b[i];
        out[i] = lit * gain + snow;
    }
    return vec4<f32>(out, c.a);
}

@fragment
fn fs_persist(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    return persist_px(load_u(src, p), load_u(aux, p), params.persistence);
}
