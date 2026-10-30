// nearest.wgsl: each pixel to the nearest palette colour, without dithering. Brute force over a
// small palette (§10); larger palettes want a 3D lookup table instead. Mirrors
// dither_color::Nearest after the conversion halftone::quantize does (clamp, then Space::color).
//   src = linear-light colours, palette = N × 1 coordinates in params.space; r8uint target.
// import: common, color

struct NearestParams {
    colors: u32,
    space: u32,
}

@group(0) @binding(0) var<uniform> params: NearestParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(3) var palette: texture_2d<f32>;

@fragment
fn fs_main(frag: VertexOut) -> @location(0) u32 {
    let p = pixel_of(frag.position);
    let c = clamp(load_u(src, p).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return nearest_index(palette, to_space(c, params.space), params.colors);
}
