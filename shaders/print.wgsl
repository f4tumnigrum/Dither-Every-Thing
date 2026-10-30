// print.wgsl: ink on paper. Mirrors print.rs. Passes:
//   fs_plates     src = the image                          -> plates
//   blur.wgsl     x then y, threshold 0                    -> bled    (only when bleed != 0)
//   fs_composite  src = plates, aux = bled (plates again when bleed == 0)
// import: common

// Salts of the three noises, as in print.rs.
const PRINT_GRAIN: u32 = 1u;
const PRINT_TEXTURE: u32 = 2u;
const PRINT_FIBRES: u32 = 3u;

struct PrintParams {
    misregister_c: vec2<f32>,
    misregister_m: vec2<f32>,
    misregister_y: vec2<f32>,
    dot_gain: f32,
    bleed: f32,
    bleed_radius: f32,
    grain: f32,
    overprint: f32,
    paper: vec3<f32>,
    texture: f32,
    texture_scale: f32,
    fibres: f32,
    fibre_length: f32,
    seed: vec2<u32>,
    frame: u32,
}

@group(0) @binding(0) var<uniform> params: PrintParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var aux: texture_2d<f32>;

fn midtone(v: f32) -> f32 {
    let u = clamp(v, 0.0, 1.0);
    return 4.0 * u * (1.0 - u);
}

@fragment
fn fs_plates(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let f = vec2<f32>(p);
    let r = vec3<f32>(
        bilinear(src, f - params.misregister_c).r,
        bilinear(src, f - params.misregister_m).g,
        bilinear(src, f - params.misregister_y).b,
    );
    let alpha = load_u(src, p).a;
    let gained = vec3<f32>(
        r.x - params.dot_gain * midtone(r.x),
        r.y - params.dot_gain * midtone(r.y),
        r.z - params.dot_gain * midtone(r.z),
    );
    return vec4<f32>(gained, alpha);
}

// print.rs fibre_at: the darkest fibre segment near a pixel, one per cell of fibre_length.
fn fibre_at(seed: vec2<u32>, p: vec2<u32>, fibre_length: f32) -> f32 {
    let len = max(fibre_length, 2.0);
    let px = f32(p.x) + 0.5;
    let py = f32(p.y) + 0.5;
    let cx = i32(floor(px / len));
    let cy = i32(floor(py / len));
    var darkest = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let i = cx + dx;
            let j = cy + dy;
            if i < 0 || j < 0 {
                continue;
            }
            let iu = u32(i);
            let ju = u32(j);
            let ox = (f32(i) + noise(seed, iu, ju, 0u)) * len;
            let oy = (f32(j) + noise(seed, iu, ju, 1u)) * len;
            var ux = noise(seed, iu, ju, 2u) * 2.0 - 1.0;
            var uy = noise(seed, iu, ju, 3u) * 2.0 - 1.0;
            let norm = sqrt(ux * ux + uy * uy);
            if norm < 1e-3 {
                continue;
            }
            ux = ux / norm;
            uy = uy / norm;
            let rx = px - ox;
            let ry = py - oy;
            let half_len = 0.5 * len;
            let t = clamp(rx * ux + ry * uy, -half_len, half_len);
            let qx = rx - ux * t;
            let qy = ry - uy * t;
            let d = sqrt(qx * qx + qy * qy);
            let line = clamp(1.0 - d / 0.75, 0.0, 1.0) * (0.3 + 0.7 * noise(seed, iu, ju, 4u));
            darkest = max(darkest, line);
        }
    }
    return darkest;
}

@fragment
fn fs_composite(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let a = load_u(src, p);
    let b = load_u(aux, p);
    var grain = 0.0;
    if params.grain != 0.0 {
        grain = noise(derive_u(params.seed, PRINT_GRAIN), p.x, p.y, params.frame) - 0.5;
    }
    var v = vec3<f32>(0.0);
    for (var i = 0u; i < 3u; i++) {
        let spread = lerp(a[i], min(a[i], b[i]), params.bleed);
        v[i] = spread - params.grain * grain * 2.0 * midtone(spread);
    }
    // Opaque inks, yellow first and cyan on top.
    var opaque = vec3<f32>(1.0);
    opaque = lerp3(opaque, vec3<f32>(1.0, 1.0, 0.0), 1.0 - clamp(v.z, 0.0, 1.0));
    opaque = lerp3(opaque, vec3<f32>(1.0, 0.0, 1.0), 1.0 - clamp(v.y, 0.0, 1.0));
    opaque = lerp3(opaque, vec3<f32>(0.0, 1.0, 1.0), 1.0 - clamp(v.x, 0.0, 1.0));
    let inked = lerp3(v, opaque, params.overprint);
    var paper = 1.0;
    if params.texture != 0.0 {
        let n = value_noise(derive_u(params.seed, PRINT_TEXTURE), p, 0u, params.texture_scale);
        paper *= 1.0 - params.texture * n;
    }
    if params.fibres != 0.0 {
        paper *= 1.0 - params.fibres * fibre_at(derive_u(params.seed, PRINT_FIBRES), p, params.fibre_length);
    }
    return vec4<f32>(inked * params.paper * paper, a.a);
}
