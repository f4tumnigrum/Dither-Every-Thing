// palette.wgsl: palette indices to colours, with palette cycling. Mirrors cycle.rs
// (PaletteMap::map_at). The indices never change; only the uniform does, so cycling costs one
// small upload per frame (§9.7, §12.5).
//   indices = r8uint palette indices, palette = N × 1 linear-light colours; the target is
//   scale times the indices in each direction, linear light (an *-srgb target encodes it).
// import: common

struct PaletteParams {
    colors: u32,
    ranges: u32,
    scale: u32,
    // Per range: first index, length, steps turned, bitcast<u32>(fraction to the next step).
    cycle: array<vec4<u32>, 16>,
}

@group(0) @binding(0) var<uniform> params: PaletteParams;
@group(0) @binding(1) var indices: texture_2d<u32>;
@group(0) @binding(3) var palette: texture_2d<f32>;

@fragment
fn fs_map(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let i = textureLoad(indices, p / vec2<u32>(max(params.scale, 1u)), 0).r;
    var from_index = i;
    var next = i;
    var fraction = 0.0;
    for (var r = 0u; r < params.ranges; r++) {
        let range = params.cycle[r];
        let first = range.x;
        let n = range.y;
        let shift = range.z;
        if i >= first && i < first + n {
            let k = i - first;
            from_index = first + (k + n - shift) % n;
            next = first + (k + 2u * n - shift - 1u) % n;
            fraction = bitcast<f32>(range.w);
            break;
        }
    }
    let a = textureLoad(palette, vec2<u32>(from_index, 0u), 0).rgb;
    if fraction > 0.0 {
        let b = textureLoad(palette, vec2<u32>(next, 0u), 0).rgb;
        return vec4<f32>(lerp3(a, b, fraction), 1.0);
    }
    return vec4<f32>(a, 1.0);
}
