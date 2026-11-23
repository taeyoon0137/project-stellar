/* @ts-self-types="./batch-sum.d.ts" */
// SDK 예제: batch buffer로 값 묶음을 한 번에 계산합니다 (XXI.3.3, ADR-0140 결정 4).
//
// 값마다 `exports.add_f32(acc, v)`를 부르는 대신, 값 전체를 WASM memory에 한 번 쓰고 `scale_f32`·`sum_f32`를 한 번씩 부른 뒤
// 결과를 한 번에 읽습니다. `wasm`은 `instantiateWasm("../wasm/compute.wasm")` 결과입니다.
import { F32Batch } from "../batch.js";

/** `values` 전체에 `k`를 곱한 값과 그 합. */
export function scaleAndSum(wasm, values, k, batch = new F32Batch(wasm)) {
  const slot = batch.write(values);
  wasm.exports.scale_f32(slot.ptr, slot.len, k);
  const sum = wasm.exports.sum_f32(slot.ptr, slot.len);
  return { sum, scaled: batch.read(slot) };
}
