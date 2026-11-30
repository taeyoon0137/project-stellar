//! SDK 예제 WASM module (XXI.3.1~XXI.3.3, ADR-0140 결정 1).
//!
//! `sdk/plugin/examples/compute.wasm`과 예제 플러그인 package의 `wasm/compute.wasm`은 이 함수가 만든 bytes입니다
//! (`stellar-plugin-bindgen`이 쓰고 drift test가 비교). 외부 WASM toolchain 없이 결정적으로 만들려고 opcode를 직접
//! 적습니다. 계산만 하고 JS 함수를 import하지 않습니다(DOM은 JS, 계산은 WASM, XXI.3.4).
//!
//! | export | 형식 | 뜻 |
//! |---|---|---|
//! | `memory` | memory(최소 1 page, 최대 [`MAX_PAGES`]) | 선형 memory |
//! | `add` | `(i32, i32) -> i32` | 정수 덧셈(호출 비용 benchmark) |
//! | `add_f32` | `(f32, f32) -> f32` | 값 하나씩 부르는 비교 경로 |
//! | `reserve` | `(bytes: i32) -> i32` | batch buffer 자리를 [`BUFFER_BASE`]에 확보하고 그 주소를 돌려줌. 모자라면 memory를 키움. 실패하면 -1 |
//! | `sum_f32` | `(ptr: i32, len: i32) -> f32` | f32 `len`개 합 |
//! | `scale_f32` | `(ptr: i32, len: i32, k: f32)` | f32 `len`개에 `k`를 곱함(제자리) |

use crate::wasm::{i32_const, valtype::F32, valtype::I32, ModuleBuilder};

/// batch buffer 시작 주소(byte). 0 근처는 비워 둡니다.
pub const BUFFER_BASE: i32 = 1024;

/// memory 최대 page 수(64 MiB).
pub const MAX_PAGES: u32 = 1024;

/// `reserve`가 받는 최대 byte 수. 이보다 크면 바로 -1입니다(주소 계산 overflow 방지).
pub const MAX_RESERVE_BYTES: i32 = 0x3fff_0000;

const END: u8 = 0x0b;

/// `end = ptr + (len << 2)`를 local 3에 둡니다.
fn end_pointer() -> Vec<u8> {
    vec![0x20, 0, 0x20, 1, 0x41, 2, 0x74, 0x6a, 0x21, 3]
}

/// 예제 module bytes.
pub fn compute_module() -> Vec<u8> {
    let mut m = ModuleBuilder::new();
    let t_add = m.func_type(&[I32, I32], &[I32]);
    let t_add_f32 = m.func_type(&[F32, F32], &[F32]);
    let t_reserve = m.func_type(&[I32], &[I32]);
    let t_sum = m.func_type(&[I32, I32], &[F32]);
    let t_scale = m.func_type(&[I32, I32, F32], &[]);
    m.memory(1, Some(MAX_PAGES));

    let add = m.func(t_add, &[], vec![0x20, 0, 0x20, 1, 0x6a, END]);
    let add_f32 = m.func(t_add_f32, &[], vec![0x20, 0, 0x20, 1, 0x92, END]);

    // reserve(bytes): bytes > MAX면 -1. need = (BASE + bytes + 65535) >> 16 page. 현재보다 크면 memory.grow, 실패면 -1.
    let mut body = vec![0x20, 0];
    body.extend(i32_const(MAX_RESERVE_BYTES));
    body.extend([0x4b, 0x04, 0x40]);
    body.extend(i32_const(-1));
    body.extend([0x0f, END]);
    body.extend(i32_const(BUFFER_BASE));
    body.extend([0x20, 0, 0x6a]);
    body.extend(i32_const(65535));
    body.push(0x6a);
    body.extend(i32_const(16));
    body.extend([0x76, 0x21, 1]);
    body.extend([0x20, 1, 0x3f, 0x00, 0x4b, 0x04, 0x40]);
    body.extend([0x20, 1, 0x3f, 0x00, 0x6b, 0x40, 0x00]);
    body.extend(i32_const(-1));
    body.extend([0x46, 0x04, 0x40]);
    body.extend(i32_const(-1));
    body.extend([0x0f, END, END]);
    body.extend(i32_const(BUFFER_BASE));
    body.push(END);
    let reserve = m.func(t_reserve, &[(1, I32)], body);

    // sum_f32(ptr, len): acc(local 2) += f32[ptr]; ptr += 4 until ptr >= end(local 3).
    let mut body = end_pointer();
    body.extend([0x02, 0x40, 0x03, 0x40]);
    body.extend([0x20, 0, 0x20, 3, 0x4f, 0x0d, 1]);
    body.extend([0x20, 2, 0x20, 0, 0x2a, 2, 0, 0x92, 0x21, 2]);
    body.extend([0x20, 0, 0x41, 4, 0x6a, 0x21, 0]);
    body.extend([0x0c, 0, END, END]);
    body.extend([0x20, 2, END]);
    let sum = m.func(t_sum, &[(1, F32), (1, I32)], body);

    // scale_f32(ptr, len, k): f32[ptr] *= k; ptr += 4 until ptr >= end(local 3).
    let mut body = end_pointer();
    body.extend([0x02, 0x40, 0x03, 0x40]);
    body.extend([0x20, 0, 0x20, 3, 0x4f, 0x0d, 1]);
    body.extend([0x20, 0, 0x20, 0, 0x2a, 2, 0, 0x20, 2, 0x94, 0x38, 2, 0]);
    body.extend([0x20, 0, 0x41, 4, 0x6a, 0x21, 0]);
    body.extend([0x0c, 0, END, END, END]);
    let scale = m.func(t_scale, &[(1, I32)], body);

    m.export_memory("memory");
    m.export_func("add", add);
    m.export_func("add_f32", add_f32);
    m.export_func("reserve", reserve);
    m.export_func("sum_f32", sum);
    m.export_func("scale_f32", scale);
    m.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_has_header_and_no_imports() {
        let bytes = compute_module();
        assert_eq!(bytes[..8], crate::wasm::HEADER);
        assert!(crate::wasm::imports(&bytes).unwrap().is_empty());
        assert_eq!(compute_module(), bytes, "결정적");
    }
}
