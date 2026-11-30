/* @ts-self-types="./wasm.d.ts" */
// Stellar 플러그인 SDK: WASM loader (XXI.3.1, ADR-0140 결정 2).
//
// 플러그인 package의 WASM module을 플러그인 WebView의 JS 실행 환경에서 직접 instantiate합니다. Stellar Host RPC를
// 거치지 않습니다. 이 module은 Host client를 import하지 않으며, 만든 뒤의 JS→WASM 호출은 보통 함수 호출입니다.

/** loader 오류. `code`는 고정 진단 code입니다. */
export class WasmLoadError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "WasmLoadError";
    this.code = code;
  }
}

function defaultBase() {
  const base = globalThis.document?.baseURI ?? globalThis.location?.href;
  if (base === undefined) {
    throw new WasmLoadError("missing-base", "package 상대 경로를 풀 base URL이 없습니다. options.base를 주세요");
  }
  return base;
}

/**
 * package 상대 경로를 package origin 안 URL로 풉니다. scheme·host가 base와 다르면 거부합니다(다른 origin의 module을
 * 받지 않음). 경로 문법과 파일 존재는 WebView scheme handler가 Host 쪽 package 규칙으로 다시 확인합니다.
 */
export function packageUrl(path, base) {
  const baseUrl = new URL(base ?? defaultBase());
  const url = new URL(path, baseUrl);
  if (url.protocol !== baseUrl.protocol || url.host !== baseUrl.host) {
    throw new WasmLoadError("outside-package", "package origin 밖 URL은 불러오지 않습니다");
  }
  return url;
}

function isResponse(value) {
  return typeof Response !== "undefined" && value instanceof Response;
}

async function fromResponse(response, imports) {
  if (!response.ok) {
    throw new WasmLoadError("fetch-failed", "WASM module을 읽지 못했습니다");
  }
  const streaming =
    typeof WebAssembly.instantiateStreaming === "function" &&
    (response.headers.get("content-type") ?? "").split(";")[0].trim() === "application/wasm";
  if (streaming) {
    return WebAssembly.instantiateStreaming(response, imports);
  }
  return WebAssembly.instantiate(await response.arrayBuffer(), imports);
}

/**
 * WASM module을 만듭니다.
 *
 * - `source`: package 상대 경로 문자열·URL, `Response`, `ArrayBuffer`·TypedArray, `WebAssembly.Module`.
 * - `options.imports`: import object. 계산 module은 보통 비웁니다(DOM은 JS 책임, XXI.3.4).
 * - `options.base`: 상대 경로 기준 URL(기본은 문서 URL). `options.fetch`: 대체 fetch(test용).
 */
export async function instantiateWasm(source, options = {}) {
  const imports = options.imports ?? {};
  let module;
  let instance;
  if (typeof source === "string" || source instanceof URL) {
    const url = packageUrl(source, options.base);
    const fetcher = options.fetch ?? globalThis.fetch;
    ({ module, instance } = await fromResponse(await fetcher(url), imports));
  } else if (isResponse(source)) {
    ({ module, instance } = await fromResponse(source, imports));
  } else if (source instanceof WebAssembly.Module) {
    module = source;
    instance = await WebAssembly.instantiate(source, imports);
  } else {
    ({ module, instance } = await WebAssembly.instantiate(source, imports));
  }
  const exports = instance.exports;
  const memory = exports.memory instanceof WebAssembly.Memory ? exports.memory : undefined;
  return { module, instance, exports, memory };
}
