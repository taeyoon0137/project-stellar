// SDK 형식 선언 검사 (ADR-0140 결정 1). `deno check sdk/plugin/tests/typecheck.ts`가 JS module의 `.d.ts`(`@ts-self-types`)로
// 아래 사용이 형식에 맞는지 봅니다. 실행하지 않습니다.
import { instantiateWasm, packageUrl, WasmLoadError } from "../wasm.js";
import { createHostClient, HOST_API_VERSION, HostRpcError, METHODS } from "../stellar-host-api.js";
import { MemoryViews } from "../memory.js";
import { BatchError, F32Batch, MAX_F32_VALUES } from "../batch.js";
import { scaleAndSum } from "../examples/batch-sum.js";

interface ComputeExports extends WebAssembly.Exports {
  add(a: number, b: number): number;
  memory: WebAssembly.Memory;
}

export async function loaderTypes(): Promise<number> {
  const wasm = await instantiateWasm<ComputeExports>("../wasm/compute.wasm", { base: "stellar-plugin://x.y/ui/" });
  const url: URL = packageUrl("../wasm/compute.wasm", "stellar-plugin://x.y/ui/");
  const error: WasmLoadError = new WasmLoadError("outside-package", url.href);
  return wasm.exports.add(1, 2) + error.code.length;
}

export async function hostTypes(): Promise<string> {
  const client = createHostClient({ send: () => {}, onMessage: () => {} });
  const info = await client.host.info({});
  const version: 1 = HOST_API_VERSION;
  const first: string = METHODS[0];
  const error = new HostRpcError({ code: "x", message: "y" });
  return info.plugin_id + version + first + error.code;
}

export function memoryTypes(memory: WebAssembly.Memory): number {
  const views = new MemoryViews(memory);
  const f32: Float32Array = views.f32();
  const stale: boolean = !views.isCurrent(f32);
  const previous: number = views.grow(1);
  return views.generation + previous + (stale ? 1 : 0) + views.dataView().byteLength;
}

export function batchTypes(wasm: { exports: WebAssembly.Exports; memory: WebAssembly.Memory }): number {
  const batch = new F32Batch(wasm);
  const slot = batch.write([1, 2, 3]);
  const copy: Float32Array = batch.read(slot);
  const { sum, scaled } = scaleAndSum(wasm, new Float32Array(4), 2, batch);
  const error = new BatchError("too-large", "x");
  return slot.ptr + copy.length + sum + scaled.length + MAX_F32_VALUES + error.code.length + batch.views.generation;
}
