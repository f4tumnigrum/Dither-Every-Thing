// color.wgsl: colour spaces and the nearest-colour scan. Mirrors dither_color's Space::color and
// Nearest::find (a plain scan, ties to the lower index), through
// crates/dither-algo-fx/src/ordered.rs (nearest_index).
// import: common

const SPACE_LINEAR: u32 = 0u;
const SPACE_SRGB: u32 = 1u;
const SPACE_OKLAB: u32 = 2u;

fn cbrt(v: f32) -> f32 {
    return sign(v) * pow(abs(v), 1.0 / 3.0);
}

// OKLab (Björn Ottosson, 2020) from linear-light sRGB: dither_color::linear_to_oklab.
fn linear_to_oklab(c: vec3<f32>) -> vec3<f32> {
    let l = cbrt(0.41222146 * c.x + 0.53633255 * c.y + 0.051445995 * c.z);
    let m = cbrt(0.2119035 * c.x + 0.6806995 * c.y + 0.10739696 * c.z);
    let s = cbrt(0.08830246 * c.x + 0.28171885 * c.y + 0.6299787 * c.z);
    return vec3<f32>(
        0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
        1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
        0.025904037 * l + 0.78277177 * m - 0.80867577 * s,
    );
}

// The coordinates of a linear-light colour in a space: Space::color.
fn to_space(c: vec3<f32>, space: u32) -> vec3<f32> {
    if space == SPACE_SRGB {
        return vec3<f32>(linear_to_srgb(c.x), linear_to_srgb(c.y), linear_to_srgb(c.z));
    }
    if space == SPACE_OKLAB {
        return linear_to_oklab(c);
    }
    return c;
}

fn distance2(a: vec3<f32>, b: vec3<f32>) -> f32 {
    let d = a - b;
    return d.x * d.x + d.y * d.y + d.z * d.z;
}

// The closest of the first count texels of an N × 1 palette texture (coordinates in the search's
// space) to c. Brute force: meant for the small palettes dithering uses (§10).
fn nearest_index(palette_coords: texture_2d<f32>, c: vec3<f32>, count: u32) -> u32 {
    var best = 0u;
    var best_distance = distance2(c, textureLoad(palette_coords, vec2<u32>(0u, 0u), 0).rgb);
    for (var i = 1u; i < count; i++) {
        let d = distance2(c, textureLoad(palette_coords, vec2<u32>(i, 0u), 0).rgb);
        if d < best_distance {
            best = i;
            best_distance = d;
        }
    }
    return best;
}
