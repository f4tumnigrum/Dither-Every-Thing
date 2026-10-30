// film.wgsl: grain, chromatic aberration and halation. Mirrors film.rs. Passes:
//   fs_lens       src = the image                          -> lens
//   blur.wgsl     x then y, threshold = halation_threshold  -> glow    (only when halation != 0)
//   fs_composite  src = lens, aux = glow (any texture when halation == 0)
// import: common

struct FilmParams {
    grain: f32,
    grain_size: f32,
    grain_color: f32,
    aberration: f32,
    halation: f32,
    halation_radius: f32,
    halation_threshold: f32,
    halation_color: vec3<f32>,
    seed: vec2<u32>,
    frame: u32,
}

@group(0) @binding(0) var<uniform> params: FilmParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var aux: texture_2d<f32>;

@fragment
fn fs_lens(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let c = load_u(src, p);
    if params.aberration == 0.0 {
        return c;
    }
    let size = vec2<f32>(textureDimensions(src));
    let hw = (size.x - 1.0) * 0.5;
    let hh = (size.y - 1.0) * 0.5;
    let dx = f32(p.x) - hw;
    let dy = f32(p.y) - hh;
    let corner = max(sqrt(hw * hw + hh * hh), 1.0);
    let k = params.aberration / corner;
    let x = f32(p.x);
    let y = f32(p.y);
    let red = bilinear(src, vec2<f32>(x - dx * k, y - dy * k)).r;
    let blue = bilinear(src, vec2<f32>(x + dx * k, y + dy * k)).b;
    return vec4<f32>(red, c.g, blue, c.a);
}

@fragment
fn fs_composite(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let c = load_u(src, p);
    var g = vec4<f32>(0.0);
    if params.halation != 0.0 {
        g = load_u(aux, p);
    }
    let scattered = luminance(g.rgb);
    var out = c.rgb + params.halation * scattered * params.halation_color;
    if params.grain == 0.0 {
        return vec4<f32>(out, c.a);
    }
    let common_grain = value_noise(derive_u(params.seed, 3u), p, params.frame, params.grain_size) - 0.5;
    for (var i = 0u; i < 3u; i++) {
        let own = value_noise(derive_u(params.seed, i), p, params.frame, params.grain_size) - 0.5;
        let n = common_grain + (own - common_grain) * params.grain_color;
        let mid = clamp(out[i], 0.0, 1.0);
        out[i] = out[i] + params.grain * n * 4.0 * mid * (1.0 - mid);
    }
    return vec4<f32>(out, c.a);
}
