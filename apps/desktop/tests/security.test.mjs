import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";

const root = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");

const config = JSON.parse(read("src-tauri/tauri.conf.json"));
const html = read("index.html");
const csp = config.app?.security?.csp ?? "";
const scope = config.app?.security?.assetProtocol?.scope ?? [];

function directives(policy) {
  const map = new Map();
  for (const part of policy.split(";")) {
    const [name, ...sources] = part.trim().split(/\s+/).filter(Boolean);
    if (name) map.set(name, sources);
  }
  return map;
}

const rules = directives(csp);

test("the content security policy is enabled", () => {
  assert.equal(typeof config.app?.security?.csp, "string");
  assert.notEqual(csp.trim(), "");
  assert.ok(rules.size > 0, "the CSP should declare at least one directive");
});

test("scripts are limited to bundled files", () => {
  const script = rules.get("script-src") ?? [];
  assert.ok(script.includes("'self'"), "script-src should allow the bundled scripts");
  assert.ok(!script.includes("'unsafe-inline'"), "inline scripts must stay blocked");
  assert.ok(!script.includes("'unsafe-eval'"), "eval must stay blocked");
  assert.ok(!script.some((source) => /^https?:/.test(source)), "remote scripts are not needed");
});

test("styles allow runtime style attributes but not remote stylesheets", () => {
  const style = rules.get("style-src") ?? [];
  assert.ok(style.includes("'self'"), "style-src should allow the bundled stylesheet");
  assert.ok(style.includes("'unsafe-inline'"), "the app sets style attributes at runtime");
  assert.ok(!style.some((source) => /^https?:/.test(source)), "remote styles are not needed");
});

test("Tauri IPC is reachable", () => {
  const connect = rules.get("connect-src") ?? [];
  assert.ok(connect.includes("ipc:"), "Tauri's IPC scheme must be allowed");
  assert.ok(connect.includes("http://ipc.localhost"), "Windows uses the IPC host");
});

test("audio can load from the asset protocol", () => {
  const connect = rules.get("connect-src") ?? [];
  const media = rules.get("media-src") ?? [];
  for (const source of ["asset:", "http://asset.localhost"]) {
    assert.ok(connect.includes(source), `connect-src should allow ${source}`);
    assert.ok(media.includes(source), `media-src should allow ${source}`);
  }
});

test("dangerous defaults are disabled", () => {
  assert.deepEqual(rules.get("object-src"), ["'none'"]);
  assert.deepEqual(rules.get("base-uri"), ["'self'"]);
  assert.deepEqual(rules.get("form-action"), ["'none'"]);
  assert.deepEqual(rules.get("frame-ancestors"), ["'none'"]);
});

test("the document contains no inline scripts", () => {
  assert.doesNotMatch(html, /<script(?![^>]*\bsrc=)[^>]*>/i);
  assert.match(html, /<script\b[^>]*\bsrc=["']\/theme-init\.js["'][^>]*>/i);
  assert.ok(existsSync(new URL("public/theme-init.js", root)));
});

test("the asset protocol is limited to app storage", () => {
  assert.ok(scope.length > 0, "the asset protocol needs the app's own directories");
  assert.ok(!scope.includes("**"), "the asset protocol must not allow every file");
  for (const pattern of scope) {
    assert.ok(
      pattern.startsWith("$DATA/Timbre/") || pattern.startsWith("$TEMP/Timbre/"),
      `unexpected asset scope pattern: ${pattern}`,
    );
  }
  assert.ok(scope.includes("$DATA/Timbre/**"));
});

test("the Windows installer hook resolves runtime DLLs from the Tauri directory", () => {
  const hook = read("src-tauri/windows-hooks.nsh");
  const windowsConfig = JSON.parse(read("src-tauri/tauri.windows.conf.json"));
  assert.equal(windowsConfig.bundle?.windows?.nsis?.installerHooks, "windows-hooks.nsh");
  assert.doesNotMatch(
    hook,
    /\$\{__FILEDIR__\}/,
    "NSIS __FILEDIR__ is the generated installer directory, not src-tauri",
  );
  for (const dll of ["crispasr.dll", "ggml.dll", "ggml-base.dll", "ggml-cpu.dll", "DirectML.dll", "vcomp140.dll"]) {
    const escaped = dll.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const bundled = new RegExp(
      'File\\s+/oname=' +
        escaped +
        '\\s+"\\$\\{TAURIDIR\\}[\\\\/]+target[\\\\/]+release[\\\\/]+' +
        escaped +
        '"',
      "i",
    );
    const cleanup = new RegExp('Delete\\s+"\\$INSTDIR[\\\\/]+' + escaped + '"', "i");
    assert.match(hook, bundled, `missing bundled ${dll}`);
    assert.match(hook, cleanup, `missing uninstall cleanup for ${dll}`);
  }
  assert.match(hook, /!macro NSIS_HOOK_POSTINSTALL[\s\S]*!insertmacro TimbreRuntimeDlls/);
  assert.match(hook, /!macro NSIS_HOOK_POSTUNINSTALL[\s\S]*Delete "\$INSTDIR\\crispasr\.dll"/);
});
