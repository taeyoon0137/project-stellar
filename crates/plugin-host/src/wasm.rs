//! 작은 WebAssembly binary 도구 (XXI.3, ADR-0140 결정 1·5).
//!
//! - [`ModuleBuilder`]: SDK 예제 WASM module([`crate::sdk_sample`])을 외부 toolchain 없이 결정적으로 만드는 encoder입니다.
//!   함수 본문은 호출자가 opcode bytes로 줍니다. 검증용 예제만 만들며 일반 compiler가 아닙니다.
//! - [`imports`]: package의 WASM module에서 import section만 읽는 decoder입니다. 책임 경계 lint(XXI.3.4)가 씁니다.
//!   package는 신뢰하지 않은 입력이므로 모든 길이를 남은 bytes와 상한으로 묶고, 형식이 틀리면 오류로 끝냅니다.

use std::fmt;

/// WASM binary magic과 version 1(`package::WASM_HEADER`와 같은 값).
pub const HEADER: [u8; 8] = crate::package::WASM_HEADER;

/// 값 형식 byte.
pub mod valtype {
    /// i32.
    pub const I32: u8 = 0x7f;
    /// i64.
    pub const I64: u8 = 0x7e;
    /// f32.
    pub const F32: u8 = 0x7d;
    /// f64.
    pub const F64: u8 = 0x7c;
}

/// LEB128 unsigned.
pub fn leb_u32(mut value: u32, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// LEB128 signed.
pub fn leb_i32(mut value: i32, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        let done = (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0);
        if done {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// `i32.const value` 명령 bytes.
pub fn i32_const(value: i32) -> Vec<u8> {
    let mut out = vec![0x41];
    leb_i32(value, &mut out);
    out
}

fn name(text: &str, out: &mut Vec<u8>) {
    leb_u32(text.len() as u32, out);
    out.extend_from_slice(text.as_bytes());
}

fn section(id: u8, content: &[u8], out: &mut Vec<u8>) {
    out.push(id);
    leb_u32(content.len() as u32, out);
    out.extend_from_slice(content);
}

struct Function {
    ty: u32,
    locals: Vec<(u32, u8)>,
    body: Vec<u8>,
}

/// 작은 WASM module encoder.
#[derive(Default)]
pub struct ModuleBuilder {
    types: Vec<(Vec<u8>, Vec<u8>)>,
    imports: Vec<(String, String, u32)>,
    functions: Vec<Function>,
    memory: Option<(u32, Option<u32>)>,
    exports: Vec<(String, u8, u32)>,
}

impl ModuleBuilder {
    /// 빈 module.
    pub fn new() -> ModuleBuilder {
        ModuleBuilder::default()
    }

    /// 함수 형식을 더하고 index를 돌려줍니다(같은 형식은 다시 씁니다).
    pub fn func_type(&mut self, params: &[u8], results: &[u8]) -> u32 {
        let key = (params.to_vec(), results.to_vec());
        if let Some(i) = self.types.iter().position(|t| *t == key) {
            return i as u32;
        }
        self.types.push(key);
        (self.types.len() - 1) as u32
    }

    /// 함수 import를 더합니다. 함수를 정의하기 전에만 부릅니다(함수 index 공간은 import가 먼저입니다).
    pub fn import_func(&mut self, module: &str, field: &str, ty: u32) -> u32 {
        assert!(self.functions.is_empty(), "import는 함수 정의보다 먼저");
        self.imports.push((module.to_owned(), field.to_owned(), ty));
        (self.imports.len() - 1) as u32
    }

    /// 정의 함수를 더하고 함수 index를 돌려줍니다. `body`는 `end`(0x0b)로 끝나야 합니다.
    pub fn func(&mut self, ty: u32, locals: &[(u32, u8)], body: Vec<u8>) -> u32 {
        assert_eq!(body.last(), Some(&0x0b), "함수 본문은 end로 끝남");
        self.functions.push(Function {
            ty,
            locals: locals.to_vec(),
            body,
        });
        (self.imports.len() + self.functions.len() - 1) as u32
    }

    /// 선형 memory 하나(64 KiB page 단위).
    pub fn memory(&mut self, min_pages: u32, max_pages: Option<u32>) {
        self.memory = Some((min_pages, max_pages));
    }

    /// 함수 export.
    pub fn export_func(&mut self, field: &str, index: u32) {
        self.exports.push((field.to_owned(), 0x00, index));
    }

    /// memory export.
    pub fn export_memory(&mut self, field: &str) {
        self.exports.push((field.to_owned(), 0x02, 0));
    }

    /// binary.
    pub fn finish(&self) -> Vec<u8> {
        let mut out = HEADER.to_vec();
        let mut content = Vec::new();
        leb_u32(self.types.len() as u32, &mut content);
        for (params, results) in &self.types {
            content.push(0x60);
            leb_u32(params.len() as u32, &mut content);
            content.extend_from_slice(params);
            leb_u32(results.len() as u32, &mut content);
            content.extend_from_slice(results);
        }
        section(1, &content, &mut out);
        if !self.imports.is_empty() {
            let mut content = Vec::new();
            leb_u32(self.imports.len() as u32, &mut content);
            for (module, field, ty) in &self.imports {
                name(module, &mut content);
                name(field, &mut content);
                content.push(0x00);
                leb_u32(*ty, &mut content);
            }
            section(2, &content, &mut out);
        }
        let mut content = Vec::new();
        leb_u32(self.functions.len() as u32, &mut content);
        for f in &self.functions {
            leb_u32(f.ty, &mut content);
        }
        section(3, &content, &mut out);
        if let Some((min, max)) = self.memory {
            let mut content = Vec::new();
            leb_u32(1, &mut content);
            match max {
                None => {
                    content.push(0x00);
                    leb_u32(min, &mut content);
                }
                Some(max) => {
                    content.push(0x01);
                    leb_u32(min, &mut content);
                    leb_u32(max, &mut content);
                }
            }
            section(5, &content, &mut out);
        }
        let mut content = Vec::new();
        leb_u32(self.exports.len() as u32, &mut content);
        for (field, kind, index) in &self.exports {
            name(field, &mut content);
            content.push(*kind);
            leb_u32(*index, &mut content);
        }
        section(7, &content, &mut out);
        let mut content = Vec::new();
        leb_u32(self.functions.len() as u32, &mut content);
        for f in &self.functions {
            let mut body = Vec::new();
            leb_u32(f.locals.len() as u32, &mut body);
            for (count, ty) in &f.locals {
                leb_u32(*count, &mut body);
                body.push(*ty);
            }
            body.extend_from_slice(&f.body);
            leb_u32(body.len() as u32, &mut content);
            content.extend_from_slice(&body);
        }
        section(10, &content, &mut out);
        out
    }
}

/// import 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKind {
    /// 함수.
    Func,
    /// table.
    Table,
    /// memory.
    Memory,
    /// global.
    Global,
    /// tag(exception handling).
    Tag,
}

/// import 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmImport {
    /// module 이름.
    pub module: String,
    /// field 이름.
    pub name: String,
    /// 종류.
    pub kind: ImportKind,
}

/// decoder 오류(고정 문구).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasmDecodeError(pub &'static str);

impl fmt::Display for WasmDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for WasmDecodeError {}

/// 한 module에서 읽을 최대 import 수.
pub const MAX_IMPORTS: u32 = 100_000;

/// import 이름 최대 byte 수.
pub const MAX_NAME_BYTES: u32 = 4096;

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, WasmDecodeError> {
        let b = *self
            .bytes
            .get(self.at)
            .ok_or(WasmDecodeError("WASM이 중간에 끝났습니다"))?;
        self.at += 1;
        Ok(b)
    }

    fn leb(&mut self) -> Result<u64, WasmDecodeError> {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let b = self.byte()?;
            value |= u64::from(b & 0x7f) << shift.min(63);
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(WasmDecodeError("LEB128 값이 너무 깁니다"))
    }

    fn u32(&mut self) -> Result<u32, WasmDecodeError> {
        u32::try_from(self.leb()?).map_err(|_| WasmDecodeError("u32 범위를 넘습니다"))
    }

    fn skip(&mut self, n: usize) -> Result<(), WasmDecodeError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.bytes.len())
            .ok_or(WasmDecodeError("길이가 남은 bytes를 넘습니다"))?;
        self.at = end;
        Ok(())
    }

    fn name(&mut self) -> Result<String, WasmDecodeError> {
        let len = self.u32()?;
        if len > MAX_NAME_BYTES {
            return Err(WasmDecodeError("import 이름이 너무 깁니다"));
        }
        let start = self.at;
        self.skip(len as usize)?;
        String::from_utf8(self.bytes[start..self.at].to_vec())
            .map_err(|_| WasmDecodeError("import 이름이 UTF-8이 아닙니다"))
    }

    fn limits(&mut self) -> Result<(), WasmDecodeError> {
        let flags = self.byte()?;
        self.leb()?;
        if flags & 0x01 != 0 {
            self.leb()?;
        }
        Ok(())
    }
}

/// module의 import 목록(선언 순). import section이 없으면 빈 목록입니다.
pub fn imports(bytes: &[u8]) -> Result<Vec<WasmImport>, WasmDecodeError> {
    if bytes.len() < HEADER.len() || bytes[..HEADER.len()] != HEADER {
        return Err(WasmDecodeError("WASM 1 binary가 아닙니다"));
    }
    let mut r = Reader {
        bytes,
        at: HEADER.len(),
    };
    while r.at < bytes.len() {
        let id = r.byte()?;
        let size = r.u32()? as usize;
        let start = r.at;
        if id != 2 {
            r.skip(size)?;
            // import section은 type section(1) 다음에만 옵니다. 그보다 뒤 section이면 import가 없습니다.
            if id > 2 {
                return Ok(Vec::new());
            }
            continue;
        }
        let count = r.u32()?;
        if count > MAX_IMPORTS {
            return Err(WasmDecodeError("import 수 상한을 넘습니다"));
        }
        let mut out = Vec::with_capacity(count.min(1024) as usize);
        for _ in 0..count {
            let module = r.name()?;
            let name = r.name()?;
            let kind = match r.byte()? {
                0x00 => {
                    r.u32()?;
                    ImportKind::Func
                }
                0x01 => {
                    r.byte()?;
                    r.limits()?;
                    ImportKind::Table
                }
                0x02 => {
                    r.limits()?;
                    ImportKind::Memory
                }
                0x03 => {
                    r.byte()?;
                    r.byte()?;
                    ImportKind::Global
                }
                0x04 => {
                    r.byte()?;
                    r.u32()?;
                    ImportKind::Tag
                }
                _ => return Err(WasmDecodeError("모르는 import 종류입니다")),
            };
            out.push(WasmImport { module, name, kind });
        }
        if r.at != start + size {
            return Err(WasmDecodeError("import section 길이가 맞지 않습니다"));
        }
        return Ok(out);
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leb_encodings() {
        let mut out = Vec::new();
        leb_u32(624_485, &mut out);
        assert_eq!(out, [0xe5, 0x8e, 0x26]);
        assert_eq!(i32_const(-1), [0x41, 0x7f]);
        assert_eq!(i32_const(64), [0x41, 0xc0, 0x00]);
        assert_eq!(i32_const(1024), [0x41, 0x80, 0x08]);
    }

    #[test]
    fn import_round_trip_and_hostile_input() {
        let mut m = ModuleBuilder::new();
        let t = m.func_type(&[valtype::I32], &[]);
        m.import_func("env", "document_query_selector", t);
        m.func(t, &[], vec![0x0b]);
        let bytes = m.finish();
        let found = imports(&bytes).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "document_query_selector");
        assert_eq!(found[0].kind, ImportKind::Func);
        // 잘린 binary와 거짓 길이는 오류입니다.
        for cut in HEADER.len() + 1..bytes.len() {
            let _ = imports(&bytes[..cut]);
        }
        let mut lying = HEADER.to_vec();
        lying.extend_from_slice(&[2, 0xff, 0xff, 0xff, 0xff, 0x0f]);
        assert!(imports(&lying).is_err());
        assert!(imports(b"\0asm\x02\0\0\0").is_err());
    }
}
