// SDK 예제 형식 선언 (XXI.3.3). 실행 코드는 `batch-sum.js`입니다.
import type { BatchWasm, F32Batch } from "../batch.js";

/** `values` 전체에 `k`를 곱한 값과 그 합. */
export declare function scaleAndSum(
  wasm: BatchWasm,
  values: ArrayLike<number>,
  k: number,
  batch?: F32Batch,
): { sum: number; scaled: Float32Array };
