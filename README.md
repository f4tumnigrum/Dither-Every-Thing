# Dither Every Thing

A workbench for dithering and the looks that come from it: error diffusion and ordered dithering,
halftone screens and print separations, ASCII and other text art, stippling and plotter lines,
old screens and palettes. The engine is written in Rust; the app is Electron, with a Web UI that
shares the same interface.

Nothing is released yet. It is built and run on macOS on Apple Silicon.

## What it does

- **Works as recipes.** A work is an image and a chain of steps, each taking the one before it.
  Start from a preset (Game Boy, Macintosh, Newsprint, PICO-8, CGA, Riso, ZX Spectrum, CRT, ASCII,
  Stipple) or add steps one by one, with every parameter in the inspector. Undo and redo, and every
  change leaves a print in the history.
- **A stage to look closely.** Zoom from the history of a work through its pipeline down to single
  pixels and the biography of one: how its color came about. Compare with the image before the
  quantizing step, or scan across it.
- **Moving pictures.** Animated GIF, APNG and WebP play as videos. Videos come in as frames (the
  first 8 seconds, at most 640 pixels and 24 frames a second). A numeric parameter can sweep over
  the loop or follow an expression of `t`; play, scrub and set the loop's length.
- **Export.** A PNG with every pixel enlarged by whole numbers, so the grain stays sharp; for a
  work that moves, its loop as a GIF (the palette exactly) or an APNG, or the frame on screen.
- **The start.** A sea of characters in which sharks hunt schools of fish, after
  [ascii-sharks](https://github.com/stackedlol/ascii-sharks). Drop an image, an animation or a
  video on the water, or begin from a few seconds of the sea itself.
- **Appearance.** Themes, type, wallpapers and window transparency; English and Simplified Chinese.

The engine is a node graph of 131 node kinds: sources, tone and color, filters, edges and
geometry, masks, halftoning, palettes, print, text, vectors, compositing, display effects,
analysis and signals. Parameters take constants, keyframes or sandboxed
[Rhai](https://rhai.rs) expressions, and results are cached. The desktop app runs
the engine as a Node-API module in a process of its own. The Web UI has no engine yet.

## Layout

- `apps/desktop`: the Electron app: main process, preload bridge, renderer and the engine host.
- `apps/web`: the same UI served in a browser.
- `packages/ui`: the shared React UI: the frame, the workbench and its stage, settings and themes.
- `packages/client`: the transport and store the UI reads from.
- `packages/render`: the off-thread render pipeline and its worker.
- `packages/protocol`: the messages between the UI and the engine, generated from the Rust types.
- `packages/engine-native`: loads the engine's Node-API module.
- `crates/`: the engine, in layers:
  - L0 `dither-base` (buffers, noise, the parallel loop) and `dither-color` (OKLab, palettes,
    nearest-color search);
  - L1 the algorithms: `dither-algo-tone`, `-filter`, `-halftone`, `-palette`, `-print`, `-text`,
    `-vector`, `-composite`, `-fx` and `-analysis`;
  - L2 `dither-graph` (the document, parameters, planning, caching and evaluation) and
    `dither-nodes` (the built-in nodes);
  - L3 `dither-io` (decoding and encoding, project files, fonts) and `dither-engine` (sessions,
    assets, expressions and the protocol);
  - L4 `dither-cli` (the `dither` command) and `dither-node` (the Node-API module).
- `shaders/`: the WGSL shader library.

## Build and test

The Node version is pinned in `.node-version` and the Rust toolchain in `rust-toolchain.toml`.
`npm run check` also needs [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny).

```sh
npm ci
npm run build:engine  # build the Node-API module into packages/engine-native
npm run dev:desktop   # the desktop app with a hot-reloading renderer
npm run dev:web       # the Web UI
npm run check         # typecheck, lint, format check, check:rust, build:engine and unit tests
npm run check:rust    # rustfmt, clippy, Rust tests, cargo-deny and the wasm32 build
npm run build         # build the desktop and Web apps
npm run test:e2e --workspace @dither/desktop   # drive the built app in Electron
```

When the shell sets `ELECTRON_RUN_AS_NODE` (as editors built on Electron do), Electron starts as
plain Node and the app and its e2e tests fail; unset it for them.

## Package

```sh
npm run package --workspace @dither/desktop        # an app in apps/desktop/dist/package
(cd apps/desktop && npx electron-builder -c.mac.identity=-)   # then installers
```

The second line builds the installers for the platform it runs on: a DMG and a ZIP on macOS, NSIS
on Windows, deb and rpm on Linux. The macOS app is signed ad hoc and not notarized, so on another
Mac it opens only from the context menu's Open, or after
`xattr -dr com.apple.quarantine /Applications/Dither.app`.

## The `dither` command

The engine runs on its own too:

```sh
cargo run --release -p dither-cli -- convert in.png -o out.png -a floyd-steinberg -p pico-8 -v
cargo run --release -p dither-cli -- list algorithms   # or kernels, palettes, spaces
cargo run --release -p dither-cli -- palette gameboy
cargo bench -p dither-algo-halftone
```

## License

Apache-2.0 ([`LICENSE`](LICENSE)). Material from third parties, under their own licenses, is listed
in [`NOTICE`](NOTICE).
