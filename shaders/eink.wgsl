// eink.wgsl: an e-ink panel. Mirrors eink.rs. Passes:
//   fs_composite  src = the image
//   fs_ghost      src = composite, aux = previous output    (skip when ghosting == 0 or no
//                                                            previous frame of the same size)
// import: common

struct EinkParams {
    levels: u32,
    black: f32,
    white: f32,
    saturation: f32,
    ghosting: f32,
    refresh: u32,
    frame: u32,
}

@group(0) @binding(0) var<uniform> params: EinkParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var aux: texture_2d<f32>;

// eink.rs gray_level: steps evenly spaced in sRGB code values.
fn gray_level(v: f32, levels: u32) -> f32 {
    if levels < 2u {
        return v;
    }
    let steps = f32(levels - 1u);
    let e = linear_to_srgb(clamp(v, 0.0, 1.0));
    return srgb_to_linear(floor(e * steps + 0.5) / steps);
}

@fragment
fn fs_composite(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let c = load_u(src, p);
    let gray = luminance(c.rgb);
    var out = c;
    for (var i = 0u; i < 3u; i++) {
        let v = gray_level(lerp(gray, c[i], params.saturation), params.levels);
        out[i] = params.black + (params.white - params.black) * v;
    }
    return out;
}

@fragment
fn fs_ghost(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let c = load_u(src, p);
    if params.refresh > 0u && params.frame % params.refresh == 0u {
        return c;
    }
    return ghost_px(c, load_u(aux, p), params.ghosting);
}
