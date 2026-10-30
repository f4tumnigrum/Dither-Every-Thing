// pixel_grid.wgsl: pixel shapes (square, round, LED dot) and grid lines. Mirrors grid.rs.
// import: common, cells

struct PixelGridParams {
    cell: u32,
    shape: u32,
    fill: f32,
    softness: f32,
    grid: f32,
    grid_opacity: f32,
    grid_color: vec3<f32>,
    background: vec3<f32>,
}

@group(0) @binding(0) var<uniform> params: PixelGridParams;
@group(0) @binding(1) var src: texture_2d<f32>;

@fragment
fn fs_main(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let cell = max(params.cell, 1u);
    let at = in_cell(p, cell);
    let c = load(src, at.centre);
    let r = params.fill * f32(cell) * 0.5;
    let cover = shape_coverage(params.shape, at.local, r, params.softness);
    let shaped = lerp3(params.background, c.rgb, cover);
    let line_x = clamp(params.grid - f32(p.x % cell), 0.0, 1.0);
    let line_y = clamp(params.grid - f32(p.y % cell), 0.0, 1.0);
    let line = max(line_x, line_y) * params.grid_opacity;
    return vec4<f32>(lerp3(shaped, params.grid_color, line), c.a);
}
