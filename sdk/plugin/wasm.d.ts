// Stellar 플러그인 SDK: WASM loader 형식 선언 (XXI.3.1, ADR-0140 결정 2). 실행 코드는 `wasm.js`입니다.

/** loader 오류. */
export declare class WasmLoadError extends Error {
  /** `missing-base` | `outside-package` | `fetch-failed`. */
  readonly code: string;
  constructor(code: string, message: string);
}

/** module 원본. 문자열은 package 상대 경로입니다. */
export type WasmSource = string | URL | Response | BufferSource | WebAssembly.Module;

/** loader 설정. */
export interface InstantiateOptions {
  /** import object. 계산 module은 보통 비웁니다. */
  imports?: WebAssembly.Imports;
  /** 상대 경로 기준 URL(기본은 문서 URL). */
  base?: string | URL;
  /** 대체 fetch(test용). */
  fetch?: (url: URL) => Promise<Response>;
}

/** 만든 module. */
export interface LoadedWasm<E extends WebAssembly.Exports = WebAssembly.Exports> {
  module: WebAssembly.Module;
  instance: WebAssembly.Instance;
  exports: E;
  /** export `memory`가 `WebAssembly.Memory`이면 그 memory. */
  memory: WebAssembly.Memory | undefined;
}

/** package 상대 경로를 package origin 안 URL로 풉니다. */
export declare function packageUrl(path: string | URL, base?: string | URL): URL;

/** WASM module을 같은 JS 실행 환경에서 직접 만듭니다(Host RPC 없음). */
export declare function instantiateWasm<E extends WebAssembly.Exports = WebAssembly.Exports>(
  source: WasmSource,
  options?: InstantiateOptions,
): Promise<LoadedWasm<E>>;
