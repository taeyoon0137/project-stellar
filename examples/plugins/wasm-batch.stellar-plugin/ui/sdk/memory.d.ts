// Stellar 플러그인 SDK: WebAssembly.Memory view helper 형식 선언 (XXI.3.2, ADR-0140 결정 3). 실행 코드는 `memory.js`입니다.

/**
 * `WebAssembly.Memory` 하나의 TypedArray·DataView 묶음. memory가 커지면 접근할 때 view를 새로 만듭니다.
 * WASM 호출 뒤에는 view를 다시 받습니다. view를 오래 들고 있지 않습니다.
 */
export declare class MemoryViews {
  constructor(memory: WebAssembly.Memory);
  /** 대상 memory. */
  readonly memory: WebAssembly.Memory;
  /** view를 새로 만든 횟수(처음 1). */
  readonly generation: number;
  /** `memory.buffer`가 바뀌었으면 view를 모두 새로 만들고 true. */
  refresh(): boolean;
  u8(): Uint8Array;
  i32(): Int32Array;
  u32(): Uint32Array;
  f32(): Float32Array;
  f64(): Float64Array;
  dataView(): DataView;
  /** view가 지금 memory buffer 위에 있는지(false면 낡은 view). */
  isCurrent(view: ArrayBufferView): boolean;
  /** memory를 `pages`(64 KiB)만큼 키우고 view를 바로 갱신합니다. 이전 page 수. */
  grow(pages: number): number;
}
