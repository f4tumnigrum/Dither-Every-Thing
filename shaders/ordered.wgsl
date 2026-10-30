// ordered.wgsl: ordered dithering of tones in 16-bit fixed point, bit for bit the CPU's result
// (§8.3). Mirrors dither_algo_halftone's ordered.rs (Tone) and tone.rs (ToneRamp::locate),
// through crates/dither-algo-fx/src/ordered.rs, which builds OrderedParams from the same Map and
// ToneRamp the CPU uses.
//   codes       r16uint: each tone as its 16-bit code (ordered::codes), quantized before the
//               shader so that no floating point is left
//   thresholds  r32uint tile of a matrix map; bind a 1 × 1 texture for other maps
//   target      r8uint palette indices
// import: common, threshold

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
    // Level l in component l % 4 of element l / 4: code | palette index << 16.
    ramp: array<vec4<u32>, 64>,
}

@group(0) @binding(0) var<uniform> params: OrderedParams;
@group(0) @binding(1) var codes: texture_2d<u32>;
@group(0) @binding(2) var thresholds: texture_2d<u32>;

fn level_code(level: u32) -> u32 {
    return params.ramp[level / 4u][level % 4u] & 0xffffu;
}

fn level_index(level: u32) -> u32 {
    return params.ramp[level / 4u][level % 4u] >> 16u;
}

@fragment
fn fs_main(frag: VertexOut) -> @location(0) u32 {
    let p = pixel_of(frag.position);
    let value = textureLoad(codes, p, 0).r;
    let last = max(params.levels, 1u) - 1u;
    var level = 0u;
    var fraction = 0u;
    if value >= level_code(last) {
        level = last;
    } else if value > level_code(0u) {
        while level_code(level + 1u) <= value {
            level++;
        }
        let low = level_code(level);
        let high = level_code(level + 1u);
        fraction = ((value - low) << 16u) / (high - low);
    }
    let t = threshold_at(params.map, params.constant, params.seed, params.frame, thresholds, p + params.origin);
    return level_index(level + select(0u, 1u, fraction > t));
}
