// cells.wgsl: cells of enlarged pixels and the shapes drawn in them. Mirrors
// crates/dither-algo-fx/src/grid.rs (in_cell, coverage, shape_coverage, round_distance).
// import: common

const SHAPE_SQUARE: u32 = 0u;
const SHAPE_ROUND: u32 = 1u;
const SHAPE_LED: u32 = 2u;

struct Cell {
    // The pixel's centre from the cell's centre, in pixels.
    local: vec2<f32>,
    // The pixel at the cell's centre, which gives the cell its colour.
    centre: vec2<i32>,
}

fn in_cell(p: vec2<u32>, cell: u32) -> Cell {
    let c = max(cell, 1u);
    let half_cell = f32(c) * 0.5;
    var out: Cell;
    out.local = vec2<f32>(p % vec2<u32>(c)) + vec2<f32>(0.5) - vec2<f32>(half_cell);
    out.centre = vec2<i32>((p / vec2<u32>(c)) * c + vec2<u32>(c / 2u));
    return out;
}

// How much of a pixel a shape covers, from the signed distance s of its centre to the edge.
fn coverage(s: f32, softness: f32) -> f32 {
    return clamp(0.5 - s / (1.0 + max(softness, 0.0)), 0.0, 1.0);
}

fn round_distance(local: vec2<f32>) -> f32 {
    return sqrt(local.x * local.x + local.y * local.y);
}

fn shape_coverage(shape: u32, local: vec2<f32>, r: f32, softness: f32) -> f32 {
    if shape == SHAPE_ROUND {
        return coverage(round_distance(local) - r, softness);
    }
    if shape == SHAPE_LED {
        let d = round_distance(local);
        var falloff = 0.0;
        if r > 0.0 {
            falloff = 1.0 - 0.6 * (d / r) * (d / r);
        }
        return coverage(d - r, softness) * max(falloff, 0.0);
    }
    return coverage(max(abs(local.x), abs(local.y)) - r, softness);
}
