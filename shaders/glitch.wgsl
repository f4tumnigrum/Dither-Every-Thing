// glitch.wgsl: channel shift, scanline jitter and block displacement. Mirrors glitch.rs.
// import: common

const GLITCH_JITTER: u32 = 1u;
const GLITCH_BLOCKS: u32 = 2u;

struct GlitchParams {
    shift: vec2<f32>,
    jitter: f32,
    jitter_rate: f32,
    jitter_height: u32,
    block: vec2<u32>,
    block_rate: f32,
    block_shift: f32,
    seed: vec2<u32>,
    frame: u32,
}

@group(0) @binding(0) var<uniform> params: GlitchParams;
@group(0) @binding(1) var src: texture_2d<f32>;

fn offset_px(n: f32, most: f32) -> i32 {
    return i32(round_away((n * 2.0 - 1.0) * most));
}

// glitch.rs source_of.
fn source_of(p: vec2<u32>) -> vec2<i32> {
    var s = vec2<i32>(p);
    let band = p.y / max(params.jitter_height, 1u);
    let jitter_seed = derive_u(params.seed, GLITCH_JITTER);
    if params.jitter != 0.0 && noise(jitter_seed, 0u, band, params.frame) < params.jitter_rate {
        s.x += offset_px(noise(jitter_seed, 1u, band, params.frame), params.jitter);
    }
    let b = p / max(params.block, vec2<u32>(1u));
    let block_seed = derive_u(params.seed, GLITCH_BLOCKS);
    if params.block_shift != 0.0 && noise(block_seed, b.x * 4u, b.y, params.frame) < params.block_rate {
        s.x += offset_px(noise(block_seed, b.x * 4u + 1u, b.y, params.frame), params.block_shift);
        s.y += offset_px(noise(block_seed, b.x * 4u + 2u, b.y, params.frame), params.block_shift * 0.25);
    }
    return s;
}

@fragment
fn fs_main(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let s = source_of(p);
    let d = vec2<i32>(i32(round_away(params.shift.x)), i32(round_away(params.shift.y)));
    let c = load(src, s);
    let red = load(src, s - d).r;
    let blue = load(src, s + d).b;
    return vec4<f32>(red, c.g, blue, c.a);
}
