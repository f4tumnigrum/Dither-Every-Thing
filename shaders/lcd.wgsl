// lcd.wgsl: handheld LCDs: dot matrix, backlight, GBA colour, ghosting. Mirrors lcd.rs. Passes:
//   fs_composite  src = the image
//   fs_ghost      src = composite, aux = previous output    (skip when ghosting == 0 or no
//                                                            previous frame of the same size)
// import: common, cells

struct LcdParams {
    cell: u32,
    gap: f32,
    grid_opacity: f32,
    grid_color: vec3<f32>,
    tint: vec3<f32>,
    leak: f32,
    gba: f32,
    ghosting: f32,
}

@group(0) @binding(0) var<uniform> params: LcdParams;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var aux: texture_2d<f32>;

// lcd.rs gba_color: the panel's steep response, then crosstalk between channels.
fn gba_color(c: vec3<f32>) -> vec3<f32> {
    let e = vec3<f32>(
        linear_to_srgb(clamp(c.x, 0.0, 1.0)),
        linear_to_srgb(clamp(c.y, 0.0, 1.0)),
        linear_to_srgb(clamp(c.z, 0.0, 1.0)),
    );
    let e2 = e * e;
    let panel = e2 * e2;
    return vec3<f32>(
        0.80 * panel.x + 0.15 * panel.y + 0.05 * panel.z,
        0.10 * panel.x + 0.75 * panel.y + 0.15 * panel.z,
        0.08 * panel.x + 0.12 * panel.y + 0.80 * panel.z,
    );
}

@fragment
fn fs_composite(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    let cell = max(params.cell, 1u);
    let at = in_cell(p, cell);
    let c = load(src, at.centre);
    let color = lerp3(c.rgb, gba_color(c.rgb), params.gba);
    let lit = (vec3<f32>(params.leak) + (1.0 - params.leak) * color) * params.tint;
    let open_x = clamp(f32(cell) - params.gap - f32(p.x % cell), 0.0, 1.0);
    let open_y = clamp(f32(cell) - params.gap - f32(p.y % cell), 0.0, 1.0);
    let cover = open_x * open_y;
    return vec4<f32>(lerp3(lit, params.grid_color, (1.0 - cover) * params.grid_opacity), c.a);
}

@fragment
fn fs_ghost(frag: VertexOut) -> @location(0) vec4<f32> {
    let p = pixel_of(frag.position);
    return ghost_px(load_u(src, p), load_u(aux, p), params.ghosting);
}
