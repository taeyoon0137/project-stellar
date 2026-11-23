/* @ts-self-types="./memory.d.ts" */
// Stellar 플러그인 SDK: WebAssembly.Memory view helper (XXI.3.2, ADR-0140 결정 3).
//
// memory가 커지면(`memory.grow`, WASM 안 `memory.grow` 포함) 이전 ArrayBuffer는 detach되고 그 위의 TypedArray는 길이 0이
// 됩니다. MemoryViews는 접근할 때마다 `memory.buffer`가 바뀌었는지 보고 바뀌었으면 view를 모두 새로 만듭니다.
//
// 규칙: WASM 호출 뒤에는 view를 다시 받습니다(`views.f32()`). view를 변수에 오래 들고 있지 않습니다.

/** `WebAssembly.Memory` 하나의 TypedArray·DataView 묶음. */
export class MemoryViews {
  #memory;
  #buffer = null;
  #generation = 0;
  #u8;
  #i32;
  #u32;
  #f32;
  #f64;
  #data;

  constructor(memory) {
    if (!(memory instanceof WebAssembly.Memory)) {
      throw new TypeError("WebAssembly.Memory가 필요합니다");
    }
    this.#memory = memory;
    this.refresh();
  }

  /** 대상 memory. */
  get memory() {
    return this.#memory;
  }

  /** view를 새로 만든 횟수(처음 1). memory가 커질 때마다 1씩 늘어납니다. */
  get generation() {
    return this.#generation;
  }

  /** `memory.buffer`가 바뀌었으면 view를 모두 새로 만들고 true를 돌려줍니다. */
  refresh() {
    const buffer = this.#memory.buffer;
    if (buffer === this.#buffer) {
      return false;
    }
    this.#buffer = buffer;
    this.#generation += 1;
    this.#u8 = new Uint8Array(buffer);
    this.#i32 = new Int32Array(buffer);
    this.#u32 = new Uint32Array(buffer);
    this.#f32 = new Float32Array(buffer);
    this.#f64 = new Float64Array(buffer);
    this.#data = new DataView(buffer);
    return true;
  }

  /** 현재 memory 전체의 Uint8Array. */
  u8() {
    this.refresh();
    return this.#u8;
  }

  /** 현재 memory 전체의 Int32Array. */
  i32() {
    this.refresh();
    return this.#i32;
  }

  /** 현재 memory 전체의 Uint32Array. */
  u32() {
    this.refresh();
    return this.#u32;
  }

  /** 현재 memory 전체의 Float32Array. */
  f32() {
    this.refresh();
    return this.#f32;
  }

  /** 현재 memory 전체의 Float64Array. */
  f64() {
    this.refresh();
    return this.#f64;
  }

  /** 현재 memory 전체의 DataView(little-endian으로 읽고 씁니다). */
  dataView() {
    this.refresh();
    return this.#data;
  }

  /** view가 지금 memory buffer 위에 있는지(false면 낡은 view). */
  isCurrent(view) {
    return view.buffer === this.#memory.buffer;
  }

  /** JS 쪽에서 memory를 `pages`(64 KiB)만큼 키우고 view를 바로 갱신합니다. 이전 page 수를 돌려줍니다. */
  grow(pages) {
    const previous = this.#memory.grow(pages);
    this.refresh();
    return previous;
  }
}
