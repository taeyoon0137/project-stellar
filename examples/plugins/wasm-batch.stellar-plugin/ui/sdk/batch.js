/* @ts-self-types="./batch.d.ts" */
// Stellar 플러그인 SDK: batch buffer (XXI.3.3, ADR-0140 결정 4).
//
// 값마다 JS↔WASM을 오가지 않고, WASM memory의 buffer 하나에 값 전체를 한 번에 복사한 뒤 계산 export를 한 번 부르고 결과를
// 한 번에 읽습니다. WASM module은 `reserve(bytes) -> ptr` export를 둡니다(자리가 모자라면 module이 memory를 키우고, 실패하면
// -1). 예제 module(`examples/compute.wasm`)은 buffer 하나를 고정 주소에 두므로 `write`는 이전 slot을 덮어씁니다.
import { MemoryViews } from "./memory.js";

/** 한 slot에 쓸 수 있는 최대 f32 개수(byte 수가 i32 양수 범위 안). */
export const MAX_F32_VALUES = 0x1fffffff;

/** batch buffer 오류. */
export class BatchError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "BatchError";
    this.code = code;
  }
}

/** f32 값 묶음을 WASM memory에 쓰고 읽는 buffer. */
export class F32Batch {
  #exports;
  #views;
  #reserve;

  /**
   * `wasm`은 `instantiateWasm` 결과(`exports`, `memory`)입니다. `options.reserve`는 자리 확보 export 이름(기본 `reserve`)입니다.
   */
  constructor(wasm, options = {}) {
    const name = options.reserve ?? "reserve";
    if (typeof wasm.exports[name] !== "function" || wasm.memory === undefined) {
      throw new BatchError("missing-export", "reserve export와 memory export가 필요합니다");
    }
    this.#exports = wasm.exports;
    this.#reserve = wasm.exports[name];
    this.#views = options.views ?? new MemoryViews(wasm.memory);
  }

  /** memory view 묶음. */
  get views() {
    return this.#views;
  }

  /** 값 전체를 한 번에 복사하고 slot `{ ptr, len }`을 돌려줍니다. */
  write(values) {
    const len = values.length;
    // WASM 주소는 i32입니다. 그보다 큰 묶음은 reserve에 넘기지 않습니다.
    if (!Number.isInteger(len) || len < 0 || len > MAX_F32_VALUES) {
      throw new BatchError("too-large", "한 번에 쓸 수 있는 값 개수를 넘습니다");
    }
    const ptr = this.#reserve(len * 4);
    if (ptr < 0 || ptr % 4 !== 0) {
      throw new BatchError("reserve-failed", "WASM buffer 자리를 얻지 못했습니다");
    }
    // reserve가 memory를 키웠을 수 있으므로 view는 지금 받습니다.
    this.#views.f32().set(values, ptr >>> 2);
    return { ptr, len };
  }

  /** slot의 현재 view(복사 없음). 다음 WASM 호출 뒤에는 낡을 수 있습니다. */
  view(slot) {
    const start = slot.ptr >>> 2;
    return this.#views.f32().subarray(start, start + slot.len);
  }

  /** slot 값을 `out`(없으면 새 Float32Array)에 한 번에 복사합니다. */
  read(slot, out) {
    const target = out ?? new Float32Array(slot.len);
    target.set(this.view(slot));
    return target;
  }
}
