import { FuseState, FuseV1Options, getCurrentFuseWire } from "@electron/fuses";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";

const expected: readonly (readonly [FuseV1Options, FuseState])[] = [
  [FuseV1Options.RunAsNode, FuseState.DISABLE],
  [FuseV1Options.EnableNodeOptionsEnvironmentVariable, FuseState.DISABLE],
  [FuseV1Options.EnableNodeCliInspectArguments, FuseState.DISABLE],
  [FuseV1Options.EnableEmbeddedAsarIntegrityValidation, FuseState.ENABLE],
  [FuseV1Options.OnlyLoadAppFromAsar, FuseState.ENABLE],
  [FuseV1Options.GrantFileProtocolExtraPrivileges, FuseState.DISABLE],
];

function defaultApp(): string | undefined {
  if (process.platform !== "darwin") {
    return undefined;
  }
  const dir = process.arch === "arm64" ? "mac-arm64" : "mac";
  return path.join(import.meta.dirname, "..", "dist", "package", dir, "Dither.app");
}

function describe(state: FuseState | undefined): string {
  return state === undefined ? "absent" : FuseState[state];
}

const app = process.argv[2] ?? defaultApp();
if (app === undefined || !existsSync(app)) {
  process.stderr.write("usage: node tools/check-artifact.ts <packaged app>\n");
  process.exit(2);
}

const wire = await getCurrentFuseWire(app);
const problems: string[] = [];
for (const [fuse, state] of expected) {
  if (wire[fuse] !== state) {
    problems.push(`${FuseV1Options[fuse]} is ${describe(wire[fuse])}, expected ${describe(state)}`);
  }
}
if (app.endsWith(".app")) {
  const plist = readFileSync(path.join(app, "Contents", "Info.plist"), "utf8");
  if (!plist.includes("<key>ElectronAsarIntegrity</key>")) {
    problems.push("Info.plist has no ElectronAsarIntegrity");
  }
}
for (const problem of problems) {
  process.stderr.write(`check-artifact: ${problem}\n`);
}
process.stdout.write(
  `check-artifact: ${problems.length === 0 ? "ok" : `${String(problems.length)} problems`} (${app})\n`,
);
process.exitCode = problems.length === 0 ? 0 : 1;
