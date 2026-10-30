// upscale.wgsl: nearest-neighbour enlargement by a whole factor. Mirrors grid.rs (upscale).
// The target is scale times the source in each direction; every output pixel copies one texel.
// import: common

struct UpscaleParams {
    scale: u32,
}

@group(0) @binding(0) var<uniform> params: UpscaleParams;
@group(0) @binding(1) var src: texture_2d<f32>;

@fragment
fn fs_main(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    return load_u(src, p / vec2<u32>(max(params.scale, 1u)));
}
