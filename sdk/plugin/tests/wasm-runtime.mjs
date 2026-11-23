// SDK WASM 경로 실행 검사와 benchmark (XXI.3.1~XXI.3.3, ADR-0140 결정 2~4).
//
// `node sdk/plugin/tests/wasm-runtime.mjs <compute.wasm>`. Rust test(`crates/plugin-host/tests/sdk_wasm.rs`)가 실행하고
// 마지막 줄 `RESULT <json>`의 측정값을 예산과 비교합니다. 실패는 예외로 끝납니다.
import { readFileSync } from "node:fs";
import { instantiateWasm, packageUrl, WasmLoadError } from "../wasm.js";

const bytes = readFileSync(process.argv[2]);
const result = {};

function check(condition, message) {
  if (!condition) {
    throw new Error(message);
  }
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
}

// --- XXI.3.1 loader: package 상대 경로 → package origin fetch → 직접 instantiate.
const base = "stellar-plugin://com.example.wasm-batch/ui/index.html";
const fetched = [];
const fakeFetch = async (url) => {
  fetched.push(url.href);
  return new Response(bytes, { headers: { "content-type": "application/wasm" } });
};
const wasm = await instantiateWasm("../wasm/compute.wasm", { base, fetch: fakeFetch });
check(fetched.length === 1 && fetched[0] === "stellar-plugin://com.example.wasm-batch/wasm/compute.wasm", "package URL");
check(wasm.memory instanceof WebAssembly.Memory, "memory export");
check(wasm.exports.add(2, 3) === 5, "add");
const fromBytes = await instantiateWasm(bytes);
const fromModule = await instantiateWasm(fromBytes.module);
check(fromModule.exports.add(40, 2) === 42, "module 원본");
let outside = "none";
try {
  packageUrl("https://example.invalid/x.wasm", base);
} catch (error) {
  outside = error instanceof WasmLoadError ? error.code : "other";
}
check(outside === "outside-package", "다른 origin 거부");
let otherPlugin = "none";
try {
  await instantiateWasm("stellar-plugin://com.example.other/wasm/x.wasm", { base, fetch: fakeFetch });
} catch (error) {
  otherPlugin = error instanceof WasmLoadError ? error.code : "other";
}
check(otherPlugin === "outside-package" && fetched.length === 1, "다른 플러그인 package 거부");

// JS→WASM add benchmark: 직접 호출 1,000,000번을 5회 재고 중앙값(ns/call)을 냅니다.
const add = wasm.exports.add;
const calls = 1_000_000;
const rounds = [];
let sink = 0;
for (let round = 0; round < 6; round++) {
  const start = process.hrtime.bigint();
  for (let i = 0; i < calls; i++) {
    sink = add(sink, 1) | 0;
  }
  const elapsed = Number(process.hrtime.bigint() - start);
  if (round > 0) {
    rounds.push(elapsed / calls);
  }
}
check(sink === 6 * calls, "add 누적");
result.add_ns_per_call = median(rounds);
result.loader_fetches = fetched;

process.stdout.write("RESULT " + JSON.stringify(result) + "\n");
