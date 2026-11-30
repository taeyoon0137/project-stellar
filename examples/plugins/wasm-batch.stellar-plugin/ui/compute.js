// 계산 연결(DOM 없음). 값 묶음을 batch buffer로 WASM에 한 번에 넘기고 결과를 한 번에 읽습니다(XXI.3.3·XXI.3.4).
import { instantiateWasm } from "./sdk/wasm.js";
import { F32Batch } from "./sdk/batch.js";

/** package의 계산 module을 만듭니다. `options`는 `instantiateWasm`에 그대로 넘깁니다(test가 fetch를 바꿈). */
export async function loadCompute(options = {}) {
  const wasm = await instantiateWasm("../wasm/compute.wasm", { base: import.meta.url, ...options });
  return { wasm, batch: new F32Batch(wasm) };
}

/** 값 전체에 `k`를 곱한 합, 개수, 첫 값. 계산은 WASM이 하고 JS는 결과만 읽습니다. */
export function summarize(compute, values, k) {
  const slot = compute.batch.write(values);
  compute.wasm.exports.scale_f32(slot.ptr, slot.len, k);
  const sum = compute.wasm.exports.sum_f32(slot.ptr, slot.len);
  const scaled = compute.batch.read(slot);
  return { sum, count: scaled.length, first: scaled[0] ?? 0 };
}
