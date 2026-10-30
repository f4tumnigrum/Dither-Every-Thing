// led.wgsl: an LED matrix display. Mirrors led.rs.
// import: common, cells

struct LedParams {
    cell: u32,
    radius: f32,
    softness: f32,
    levels: u32,
    off: f32,
    glow: f32,
    background: vec3<f32>,
}

@group(0) @binding(0) var<uniform> params: LedParams;
@group(0) @binding(1) var src: texture_2d<f32>;

// led.rs quantize: evenly spaced steps of light.
fn quantize_level(v: f32, levels: u32) -> f32 {
    if levels < 2u {
        return v;
    }
    let steps = f32(levels - 1u);
    return floor(clamp(v, 0.0, 1.0) * steps + 0.5) / steps;
}

@fragment
fn fs_main(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let cell = max(params.cell, 1u);
    let at = in_cell(p, cell);
    let c = load(src, at.centre);
    let q = vec3<f32>(
        quantize_level(c.r, params.levels),
        quantize_level(c.g, params.levels),
        quantize_level(c.b, params.levels),
    );
    let lit = vec3<f32>(params.off) + (1.0 - params.off) * q;
    let d = round_distance(at.local);
    let r = params.radius * f32(cell);
    let cover = coverage(d - r, params.softness);
    let reach = clamp(1.0 - max(d - r, 0.0) / (0.5 * f32(cell)), 0.0, 1.0);
    let halo = params.glow * reach * reach;
    let out = params.background * (1.0 - cover) + lit * cover + lit * halo * (1.0 - cover);
    return vec4<f32>(out, c.a);
}
