// threshold.wgsl: where ordered dithering takes its thresholds, as dither_algo_halftone's
// map.rs (Map::at). Values are in 0..65536 and compared with 16-bit fractions, so everything but
// interleaved gradient noise is integer arithmetic and exact.
// import: common

const MAP_CONSTANT: u32 = 0u;
const MAP_MATRIX: u32 = 1u;
const MAP_WHITE_NOISE: u32 = 2u;
const MAP_IGN: u32 = 3u;

// Interleaved gradient noise (Jimenez, 2014) as map.rs computes it. Floating point: a compiler
// that fuses the multiply-adds can move a threshold (see README.md).
fn ign(x: u32, y: u32, frame: u32) -> u32 {
    let shift = 5.588238 * f32(frame % 64u);
    let fx = f32(x) + shift;
    let fy = f32(y) + shift;
    let inner = 0.06711056 * fx + 0.00583715 * fy;
    let outer = 52.982918 * (inner - floor(inner));
    return u32((outer - floor(outer)) * 65536.0);
}

// The threshold of a map at absolute coordinates p. tile is the r32uint tile of a matrix map.
fn threshold_at(map: u32, constant: u32, seed: vec2<u32>, frame: u32, tile: texture_2d<u32>, p: vec2<u32>) -> u32 {
    if map == MAP_MATRIX {
        let size = textureDimensions(tile);
        return textureLoad(tile, p % size, 0).r;
    }
    if map == MAP_WHITE_NOISE {
        return hash_u16(hash_coord(seed, p.x, p.y, frame));
    }
    if map == MAP_IGN {
        return ign(p.x, p.y, frame);
    }
    return constant;
}
