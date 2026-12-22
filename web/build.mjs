#!/usr/bin/env node
// Build web/dist/tjex.html: one self-contained page with the tjex core and
// jaq compiled to WebAssembly (gzip-compressed and base64-encoded inline).
//
//   node web/build.mjs            # cargo build + (optional) wasm-opt + inline
//   node web/build.mjs --release  # the same, without the sample data: the page
//                                 # starts with a null input
//
// wasm-opt (from binaryen) is used if it is on the PATH or given in $WASM_OPT;
// it makes the page somewhat smaller but is not required.

import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync, existsSync, mkdtempSync } from "node:fs";
import { gzipSync, constants } from "node:zlib";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const target = "wasm32-unknown-unknown";
const run = (cmd, args) => execFileSync(cmd, args, { cwd: here, stdio: "inherit" });

run("cargo", ["build", "--release", "--target", target]);
let wasm = join(here, "target", target, "release", "tjex_web.wasm");

const wasmOpt = process.env.WASM_OPT || "wasm-opt";
try {
  const out = join(mkdtempSync(join(tmpdir(), "tjex-web-")), "opt.wasm");
  execFileSync(wasmOpt, ["-O3", "--all-features", wasm, "-o", out], { stdio: "inherit" });
  wasm = out;
} catch {
  console.warn(`(${wasmOpt} not available, skipping wasm-opt)`);
}

const bytes = readFileSync(wasm);
const gz = gzipSync(bytes, { level: constants.Z_BEST_COMPRESSION });
const template = readFileSync(join(here, "index.html"), "utf8");
const placeholder = "__TJEX_WASM_GZ_BASE64__";
if (!template.includes(placeholder)) throw new Error("placeholder missing from index.html");
let html = template.replace(placeholder, gz.toString("base64"));
if (process.argv.includes("--release")) {
  const sample = /(<script id="sample" type="application\/json">)[\s\S]*?(<\/script>)/;
  if (!sample.test(html)) throw new Error("sample data missing from index.html");
  html = html.replace(sample, "$1$2");
}

mkdirSync(join(here, "dist"), { recursive: true });
const outFile = join(here, "dist", "tjex.html");
writeFileSync(outFile, html);
const kb = (n) => (n / 1024).toFixed(0) + " KB";
console.log(`wasm ${kb(bytes.length)}, gzipped ${kb(gz.length)} -> ${outFile} (${kb(html.length)})`);
if (!existsSync(outFile)) process.exit(1);
