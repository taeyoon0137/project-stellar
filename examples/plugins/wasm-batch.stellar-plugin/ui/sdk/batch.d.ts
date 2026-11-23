// Stellar 플러그인 SDK: batch buffer 형식 선언 (XXI.3.3, ADR-0140 결정 4). 실행 코드는 `batch.js`입니다.
import type { MemoryViews } from "./memory.js";

/** 한 slot에 쓸 수 있는 최대 f32 개수. */
export declare const MAX_F32_VALUES: number;

/** batch buffer 오류. */
export declare class BatchError extends Error {
  /** `missing-export` | `too-large` | `reserve-failed`. */
  readonly code: string;
  constructor(code: string, message: string);
}

/** WASM memory 안 값 묶음 위치. */
export interface F32Slot {
  /** byte 주소(4의 배수). */
  ptr: number;
  /** 값 개수. */
  len: number;
}

/** batch buffer를 쓰는 WASM module(`instantiateWasm` 결과와 같은 모양). */
export interface BatchWasm {
  exports: WebAssembly.Exports;
  memory: WebAssembly.Memory | undefined;
}

/** batch buffer 설정. */
export interface F32BatchOptions {
  /** 자리 확보 export 이름(기본 `reserve`). */
  reserve?: string;
  /** 같은 memory의 view 묶음을 함께 쓸 때. */
  views?: MemoryViews;
}

/** f32 값 묶음을 WASM memory에 쓰고 읽는 buffer. */
export declare class F32Batch {
  constructor(wasm: BatchWasm, options?: F32BatchOptions);
  readonly views: MemoryViews;
  /** 값 전체를 한 번에 복사합니다. */
  write(values: ArrayLike<number>): F32Slot;
  /** slot의 현재 view(복사 없음). */
  view(slot: F32Slot): Float32Array;
  /** slot 값을 한 번에 복사합니다. */
  read(slot: F32Slot, out?: Float32Array): Float32Array;
}
