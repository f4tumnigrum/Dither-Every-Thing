// Builds crates/dither-node and puts the binary where loadEngine finds it.
import { spawnSync } from "node:child_process";
import { copyFileSync, rmSync } from "node:fs";
import path from "node:path";
import { binaryName } from "../src/index.ts";

const root = path.resolve(import.meta.dirname, "../../..");
const debug = process.argv.includes("--debug");
const args = ["build", "-p", "dither-node", ...(debug ? [] : ["--release"])];
const result = spawnSync("cargo", args, { cwd: root, stdio: "inherit" });
if (result.status !== 0) {
  process.exit(result.status ?? 1);
}
const library: Record<string, string> = {
  darwin: "libdither_node.dylib",
  linux: "libdither_node.so",
  win32: "dither_node.dll",
};
const built = library[process.platform];
if (built === undefined) {
  process.stderr.write(`build: no engine build for ${process.platform}\n`);
  process.exit(1);
}
const target = path.resolve(root, process.env["CARGO_TARGET_DIR"] ?? "target");
const from = path.join(target, debug ? "debug" : "release", built);
const to = path.join(import.meta.dirname, "..", binaryName());
// Replace rather than overwrite: macOS keeps a loaded image's code signature by inode.
rmSync(to, { force: true });
copyFileSync(from, to);
process.stdout.write(`build: ${path.relative(root, to)}\n`);
