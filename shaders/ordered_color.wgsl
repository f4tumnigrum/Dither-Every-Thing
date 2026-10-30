// ordered_color.wgsl: ordered dithering of colours: offset each colour by its threshold, then
// take the nearest palette colour. Mirrors dither_algo_halftone's ordered.rs (Color) through
// crates/dither-algo-fx/src/ordered.rs (Ordered::color_at). Floating point, so within the
// tolerance in README.md.
//   src         colours already in the palette's space (what dither() takes)
//   thresholds  r32uint tile of a matrix map; bind a 1 × 1 texture for other maps
//   palette     N × 1: the palette's coordinates in the same space (Nearest::coords)
//   target      r8uint palette indices
// import: common, threshold, color

struct OrderedParams {
    map: u32,
    constant: u32,
    frame: u32,
    levels: u32,
    seed: vec2<u32>,
    origin: vec2<u32>,
    spread: f32,
    chroma: f32,
    colors: u32,
    ramp: array<vec4<u32>, 64>,
}

@group(0) @binding(0) var<uniform> params: OrderedParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var thresholds: texture_2d<u32>;
@group(0) @binding(3) var palette: texture_2d<f32>;

@fragment
fn fs_main(frag: VertexOut) -> @location(0) u32 {
    let p = pixel_of(frag.position);
    let c = load_u(src, p).rgb;
    let t = threshold_at(params.map, params.constant, params.seed, params.frame, thresholds, p + params.origin);
    let offset = (f32(t) * (1.0 / 65536.0) - 0.5) * params.spread;
    let color = vec3<f32>(c.x + offset, c.y + offset * params.chroma, c.z + offset * params.chroma);
    return nearest_index(palette, color, params.colors);
}
