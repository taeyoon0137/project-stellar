// SDK WASM 경로 실행 검사와 benchmark (XXI.3.1~XXI.3.3, ADR-0140 결정 2~4).
//
// `node sdk/plugin/tests/wasm-runtime.mjs <compute.wasm>`. Rust test(`crates/plugin-host/tests/sdk_wasm.rs`)가 실행하고
// 마지막 줄 `RESULT <json>`의 측정값을 예산과 비교합니다. 실패는 예외로 끝납니다.
import { readFileSync } from "node:fs";
import { instantiateWasm, packageUrl, WasmLoadError } from "../wasm.js";
import { MemoryViews } from "../memory.js";
import { F32Batch } from "../batch.js";
import { scaleAndSum } from "../examples/batch-sum.js";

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

// --- XXI.3.2 memory growth fixture: WASM 안 grow 뒤 이전 view는 낡고 MemoryViews는 새 view를 줍니다.
const grower = await instantiateWasm(bytes);
const views = new MemoryViews(grower.memory);
const before = views.f32();
const beforeLength = before.length;
const firstGeneration = views.generation;
check(views.isCurrent(before), "처음 view는 현재");
const bigBytes = 8 * 1024 * 1024;
const ptr = grower.exports.reserve(bigBytes);
check(ptr === 1024, "reserve 주소");
check(!views.isCurrent(before), "grow 뒤 이전 view는 낡음");
check(before.length === 0, "detach된 view 길이 0");
const after = views.f32();
check(views.generation === firstGeneration + 1, "generation 증가");
check(after.length * 4 === grower.memory.buffer.byteLength && after.length > beforeLength, "새 view 길이");
const count = bigBytes / 4;
after.fill(0.5, ptr >>> 2, (ptr >>> 2) + count);
check(grower.exports.sum_f32(ptr, count) === count * 0.5, "새 view로 쓴 값을 WASM이 읽음");
const pagesBefore = grower.memory.buffer.byteLength / 65536;
check(views.grow(1) === pagesBefore, "JS grow 이전 page 수");
check(views.generation === firstGeneration + 2 && views.isCurrent(views.u8()), "JS grow 뒤 즉시 갱신");
check(views.refresh() === false, "바뀌지 않으면 갱신하지 않음");
views.dataView().setFloat32(ptr, 3.5, true);
check(views.f32()[ptr >>> 2] === 3.5, "DataView와 Float32Array가 같은 buffer");
result.growth = {
  generations: views.generation,
  stale_length: before.length,
  pages: grower.memory.buffer.byteLength / 65536,
};

// --- XXI.3.3 batch buffer benchmark: 100,000값을 한 번에 쓰고 scale·sum 한 번씩 부른 뒤 한 번에 읽습니다.
const batchWasm = await instantiateWasm(bytes);
const batch = new F32Batch(batchWasm);
const valueCount = 100_000;
const values = new Float32Array(valueCount);
for (let i = 0; i < valueCount; i++) {
  values[i] = (i % 7) * 0.25;
}
let expected = 0;
for (let i = 0; i < valueCount; i++) {
  expected = Math.fround(expected + Math.fround(values[i] * 2));
}
const batchRounds = [];
let last;
for (let round = 0; round < 22; round++) {
  const start = process.hrtime.bigint();
  last = scaleAndSum(batchWasm, values, 2, batch);
  const elapsed = Number(process.hrtime.bigint() - start) / 1e6;
  if (round > 0) {
    batchRounds.push(elapsed);
  }
}
check(last.sum === expected, "batch 합");
check(last.scaled.length === valueCount && last.scaled[3] === values[3] * 2, "batch 결과 읽기");
// 비교용: 값마다 export를 부르는 경로(lint가 지적하는 형태, 예산 판정에 쓰지 않음).
const perValueRounds = [];
const addF32 = batchWasm.exports.add_f32;
for (let round = 0; round < 22; round++) {
  const start = process.hrtime.bigint();
  let acc = 0;
  for (let i = 0; i < valueCount; i++) {
    acc = addF32(acc, values[i] * 2);
  }
  const elapsed = Number(process.hrtime.bigint() - start) / 1e6;
  if (round > 0) {
    perValueRounds.push(elapsed);
  }
  check(acc === expected, "값마다 경로 합");
}
const failure = (length) => {
  try {
    batch.write({ length });
    return "none";
  } catch (error) {
    return error.code ?? "other";
  }
};
check(failure(0x40000000) === "too-large", "i32 주소 범위 밖 거부");
check(failure(0x0fffffff) === "reserve-failed", "module이 자리를 못 주면 보고");
result.batch = {
  values: valueCount,
  batch_ms: median(batchRounds),
  per_value_ms: median(perValueRounds),
};

process.stdout.write("RESULT " + JSON.stringify(result) + "\n");
