# Shader library

WGSL shared by the engine's wgpu runtime (`dither-gpu`, exports and the native preview) and the
renderer's WebGPU worker (`@dither/render`, display-stage effects at interactive rates), as in
design §10 and §12.5. Each module has a CPU reference in `crates/dither-algo-fx` with the same
arithmetic; `crates/dither-algo-fx/tests/wgsl.rs` parses and validates every module with naga and
checks each uniform against its Rust parameter struct.

## Modules

| Module | Kind | CPU reference | Passes (fragment entry points, in order) |
|---|---|---|---|
| `common` | library | `pixel.rs`, `temporal.rs`, `dither_base::hash` | `vs_main` (vertex) |
| `cells` | library | `grid.rs` | |
| `color` | library | `dither_color::Space`, `ordered::nearest_index` | |
| `threshold` | library | `dither_algo_halftone::Map::at`, `ordered::Ordered::threshold_at` | |
| `upscale` | effect | `grid::upscale` | `fs_main` |
| `pixel_grid` | effect | `grid::pixel_grid` | `fs_main` |
| `blur` | effect | `blur::blur` | `fs_main` (run along x, then y) |
| `crt` | effect | `crt::crt` | `fs_beam`, *blur ×2*, `fs_composite`, `fs_persist` |
| `lcd` | effect | `lcd::lcd` | `fs_composite`, `fs_ghost` |
| `led` | effect | `led::led` | `fs_main` |
| `eink` | effect | `eink::eink` | `fs_composite`, `fs_ghost` |
| `print` | effect | `print::print` | `fs_plates`, *blur ×2*, `fs_composite` |
| `film` | effect | `film::film` | `fs_lens`, *blur ×2*, `fs_composite` |
| `glitch` | effect | `glitch::glitch` | `fs_main` |
| `ordered` | quantize | `dither_algo_halftone::dither`, tone input, ordered maps | `fs_main` |
| `ordered_color` | quantize | `dither_algo_halftone::dither`, colour input, ordered maps | `fs_main` |
| `nearest` | quantize | `Nearest::find` after `Space::color` | `fs_main` |
| `palette` | display | `cycle::PaletteMap::map_at` | `fs_map` |

The comment at the top of each effect says what to bind at each pass and when a pass is skipped.

## Imports

A module's first comment lines may include `// import: a, b`. A loader concatenates the imported
modules first, each once, dependencies before dependents, then the module itself;
`dither_algo_fx::shaders::expand(name)` does exactly that and is the reference. The result is plain
WGSL with no preprocessor left, so the same text goes to wgpu and to the browser (and through naga
to GLSL ES 3.0 for the WebGL2 fallback, §12.5). Library modules declare no bindings; names they
define (`load`, `lerp3`, `noise`, `VertexOut`, …) are reserved in every effect.

## Layout convention

Every effect is a full-screen fragment pass:

- **Vertex stage**: `vs_main` from `common`. Draw 3 vertices, no vertex buffers; one triangle
  covers the target.
- **Fragment stage**: `fn fs_<pass>(frag: VertexOut) -> @location(0) …`. The pixel is
  `pixel_of(frag.position)`, integer coordinates of the target, origin top left.
- **Bind group 0** holds everything, the same layout for every pass of a module:

  | Binding | Name | Type | Contents |
  |---|---|---|---|
  | 0 | `params` | `var<uniform> <Effect>Params` | the effect's parameters |
  | 1 | `src` (or `indices`, `codes`) | `texture_2d<f32>` (`texture_2d<u32>` for indices and tone codes) | the pass's main input |
  | 2 | `aux` (or `thresholds`) | `texture_2d<f32>` (`texture_2d<u32>` for thresholds) | a second input: blurred light, the previous output, a threshold tile |
  | 3 | `palette` | `texture_2d<f32>`, `N × 1` | palette colours or their coordinates in a space |

  Nothing else. Modules that do not use a binding do not declare it.
- **Textures** are read only with `textureLoad` (through `load`, `load_u` and `bilinear` in
  `common`), never through a sampler, so the CPU can do the same arithmetic and `rgba32float`
  needs no filtering feature. Loads clamp to the edge.
- **Colour** is linear light with sRGB primaries and straight alpha, `rgba16float` or
  `rgba32float`, as `dither_base::Image`. Gray images are uploaded with R = G = B. Alpha passes
  through unchanged. The display encodes to sRGB at the very end (an `*-srgb` target or a final
  pass); nothing here does.
- **Index targets** (`ordered`, `ordered_color`, `nearest`) are `r8uint` and the shader returns
  `u32`. `ordered` reads tones already quantized to 16-bit codes (`r16uint`,
  `dither_algo_fx::ordered::codes`), so no floating point decides a tone result.

### Uniform structs

- One struct per effect, named `<Effect>Params`, declared in the module, bound as `params`.
- The fields are those of the Rust struct declared with `dither_algo_fx::uniform!`, in the same
  order and with the same names. `Uniform::layout()` computes their offsets by the WGSL rules and
  `Uniform::to_bytes()` writes the buffer; the test checks the layout against naga's reflection of
  the shader. Never reorder one side alone.
- Types: `f32`, `u32`, `i32`, `vec2/3/4<f32>`, `vec2<u32>`, `vec2<i32>`, `vec4<u32>`, and
  `array<vec4<u32>, N>`. A Rust `bool` travels as `u32` (0 or 1); a choice (`choice!` enum) as `u32`
  with a WGSL constant `PREFIX_VARIANT` per variant (`MASK_SLOT`), also checked by the test.
- A 64-bit seed (`uniform::Seed`) travels as `vec2<u32>`, low word first. `common` hashes in
  pairs of 32-bit words and gives the same bits as `dither_base::hash::{mix64, derive, coord}`.
- The buffer is the struct padded to a multiple of 16 bytes.

## Agreement with the CPU

- **Exact**: integer work. The coordinate hash and everything decided from it (glitch rows and
  blocks, fibre placement); ordered tone dithering, which compares 16-bit codes against `u16`
  thresholds (§8.3); white-noise and matrix thresholds; palette indices and cycling shifts;
  upscaling, which only copies texels.
- **Within 1e-4 in linear light**: floating-point effects. Both sides run the same operations in
  the same order, and `lerp` is written out (`a·(1−t) + b·t`, exact at both ends) because WGSL's
  `mix` leaves its formula open. But WGSL allows `exp`, `pow`, `sqrt` and division a few ULP of error
  and lets compilers contract `a·b + c` into a fused multiply-add, which the CPU never does (§8.3).
- **Exceptions to the tolerance**: where a tiny difference crosses a hard decision, a pixel can
  differ by a whole step: the border of a curved CRT, a glitch offset or a gray level rounding the
  other way, an LED or e-ink quantization step, a colour almost equidistant from two palette
  entries (`ordered_color`, `nearest`), interleaved gradient noise (whose `fract` of a product amplifies
  a fused multiply-add into a different 16-bit threshold), and sRGB/OKLab conversions, where the
  CPU uses `libm` (and a table for sRGB, within 2e-5) and the GPU uses `pow`.
- For bit-exact results (canonical mode, print delivery) the engine runs the CPU path (§8.3).
