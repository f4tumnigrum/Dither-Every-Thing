// blur.wgsl: one pass of a separable Gaussian blur, with an optional bright pass. Mirrors blur.rs.
// Effects that glow (CRT bloom, film halation, print bleed) run it along x, then along y with
// threshold 0.
// import: common

const AXIS_X: u32 = 0u;
const AXIS_Y: u32 = 1u;

struct BlurParams {
    radius: f32,
    threshold: f32,
    axis: u32,
}

@group(0) @binding(0) var<uniform> params: BlurParams;
@group(0) @binding(1) var src: texture_2d<f32>;

fn bright(v: vec4<f32>) -> vec4<f32> {
    if params.threshold > 0.0 {
        return max(v - vec4<f32>(params.threshold), vec4<f32>(0.0));
    }
    return v;
}

@fragment
fn fs_main(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pixel_of(frag.position));
    var taps = 0;
    if params.radius > 0.0 {
        taps = i32(ceil(params.radius));
    }
    let sigma = max(params.radius / 2.5, 1e-3);
    let k = -0.5 / (sigma * sigma);
    var step = vec2<i32>(1, 0);
    if params.axis == AXIS_Y {
        step = vec2<i32>(0, 1);
    }
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = -taps; i <= taps; i++) {
        let w = exp(k * f32(i * i));
        sum += w * bright(load(src, p + i * step));
        total += w;
    }
    return sum / total;
}
