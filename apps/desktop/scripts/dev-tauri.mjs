// Stage Linux runtime libraries after Cargo has built crispasr-sys, then hand
// off to the Vite dev server that Tauri waits on.

import { spawnSync } from "node:child_process";
import path from "node:path";

function run(command, args) {
  const result = spawnSync(command, args, { stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

if (process.platform === "linux") {
  run("cargo", ["build", "--manifest-path", "src-tauri/Cargo.toml"]);
  const targetRoot = process.env.CARGO_TARGET_DIR
    ? path.resolve(process.env.CARGO_TARGET_DIR)
    : path.resolve("src-tauri/target");
  const stager = path.join(targetRoot, "stage-linux-runtime");
  run("rustc", ["scripts/stage-linux-runtime.rs", "-o", stager]);
  run(stager, [path.join(targetRoot, "debug")]);
}

run("npm", ["run", "dev"]);
