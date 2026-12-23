//! Git 출력 디코딩 (XIV.1.5).
//!
//! Git stdout/stderr와 경로는 **원시 바이트가 정본**입니다. 표시용 텍스트는 다음 순서로 만듭니다.
//!
//! 1. **UTF-8 우선**: 유효한 UTF-8이면 그대로 텍스트로 씁니다([`TextEncoding::Utf8`]).
//! 2. **invalid sequence replacement 표시**: 유효하지 않은 바이트열은 U+FFFD로 바꾼 표시용
//!    텍스트를 만들고, 바뀐 sequence 수를 [`TextEncoding::Lossy`]로 구분해 기록합니다.
//! 3. **raw bytes 보존**: 어느 경우에도 원시 바이트를 함께 보존합니다. 표시용 텍스트를 다시
//!    경로·식별자로 쓰지 않습니다.
//!
//! machine parse는 `-z`(NUL 종료 레코드) 또는 안정 형식만 사용합니다. `-z` 없는 경로 출력은
//! `core.quotePath`에 따라 C 스타일로 quote되어 원시 바이트가 아니므로 해석하지 않습니다.

use std::path::PathBuf;

/// 텍스트 디코딩 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    /// 유효한 UTF-8(표시 텍스트 == 원시 바이트).
    Utf8,
    /// 유효하지 않은 sequence를 U+FFFD로 바꿈(표시 전용).
    Lossy {
        /// 바뀐 invalid sequence 수.
        replaced_sequences: usize,
    },
}

/// 원시 바이트와 표시용 텍스트를 함께 가진 Git 출력 텍스트.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitText {
    raw: Vec<u8>,
    display: String,
    encoding: TextEncoding,
}

impl GitText {
    /// 원시 바이트를 UTF-8 우선으로 디코딩합니다.
    pub fn decode(raw: Vec<u8>) -> GitText {
        match String::from_utf8(raw) {
            Ok(text) => GitText {
                raw: text.as_bytes().to_vec(),
                display: text,
                encoding: TextEncoding::Utf8,
            },
            Err(err) => {
                let raw = err.into_bytes();
                let replaced_sequences = raw
                    .utf8_chunks()
                    .filter(|chunk| !chunk.invalid().is_empty())
                    .count();
                let display = String::from_utf8_lossy(&raw).into_owned();
                GitText {
                    raw,
                    display,
                    encoding: TextEncoding::Lossy { replaced_sequences },
                }
            }
        }
    }

    /// 바이트 slice에서 디코딩합니다.
    pub fn from_bytes(raw: &[u8]) -> GitText {
        GitText::decode(raw.to_vec())
    }

    /// 원시 바이트(정본).
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    /// 원시 바이트를 꺼냅니다.
    pub fn into_raw(self) -> Vec<u8> {
        self.raw
    }

    /// 유효한 UTF-8일 때만 텍스트를 반환합니다(대체 문자 텍스트는 반환하지 않음).
    pub fn as_utf8(&self) -> Option<&str> {
        match self.encoding {
            TextEncoding::Utf8 => Some(&self.display),
            TextEncoding::Lossy { .. } => None,
        }
    }

    /// 표시용 텍스트(invalid sequence는 U+FFFD).
    pub fn display(&self) -> &str {
        &self.display
    }

    /// 디코딩 상태.
    pub fn encoding(&self) -> TextEncoding {
        self.encoding
    }

    /// 대체 문자가 들어간 표시용 텍스트인지.
    pub fn is_lossy(&self) -> bool {
        matches!(self.encoding, TextEncoding::Lossy { .. })
    }
}

/// `-z` 출력 해석 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZParseError {
    /// 마지막 레코드가 NUL로 끝나지 않음(잘린 출력).
    Unterminated {
        /// 끝나지 않은 레코드의 시작 offset.
        offset: usize,
        /// 끝나지 않은 바이트(보존).
        trailing: Vec<u8>,
    },
}

impl std::fmt::Display for ZParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZParseError::Unterminated { offset, trailing } => write!(
                f,
                "NUL로 끝나지 않은 -z 레코드(offset {offset}, {} bytes)",
                trailing.len()
            ),
        }
    }
}

impl std::error::Error for ZParseError {}

/// `-z` 출력(NUL 종료 레코드)을 레코드 slice로 나눕니다. 빈 입력은 레코드 0개입니다.
///
/// 모든 레코드는 NUL로 끝나야 합니다. 마지막 바이트가 NUL이 아니면 잘린 출력으로 보고
/// [`ZParseError::Unterminated`]를 반환합니다(부분 레코드를 정상 값으로 쓰지 않음).
pub fn split_nul_terminated(bytes: &[u8]) -> Result<Vec<&[u8]>, ZParseError> {
    let mut records = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        match bytes[start..].iter().position(|b| *b == 0) {
            Some(len) => {
                records.push(&bytes[start..start + len]);
                start += len + 1;
            }
            None => {
                return Err(ZParseError::Unterminated {
                    offset: start,
                    trailing: bytes[start..].to_vec(),
                })
            }
        }
    }
    Ok(records)
}

/// Git이 출력한 경로(원시 바이트 보존).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GitPath {
    raw: Vec<u8>,
}

impl GitPath {
    /// 원시 바이트로 경로를 만듭니다.
    pub fn from_bytes(raw: &[u8]) -> GitPath {
        GitPath { raw: raw.to_vec() }
    }

    /// 원시 바이트(정본).
    pub fn as_bytes(&self) -> &[u8] {
        &self.raw
    }

    /// UTF-8 우선 디코딩 결과(표시용).
    pub fn text(&self) -> GitText {
        GitText::from_bytes(&self.raw)
    }

    /// 로컬 파일시스템 경로로 변환합니다(unix: 원시 바이트 그대로, Windows: UTF-8일 때만).
    pub fn to_path_buf(&self) -> Option<PathBuf> {
        path_from_git_bytes(&self.raw)
    }
}

/// `-z` 경로 목록 출력을 [`GitPath`] 목록으로 해석합니다.
pub fn parse_nul_paths(bytes: &[u8]) -> Result<Vec<GitPath>, ZParseError> {
    Ok(split_nul_terminated(bytes)?
        .into_iter()
        .map(GitPath::from_bytes)
        .collect())
}

/// Git이 출력한 경로 바이트를 로컬 경로로 변환합니다(unix: 원시 바이트 그대로).
#[cfg(unix)]
pub fn path_from_git_bytes(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

/// Git이 출력한 경로 바이트를 로컬 경로로 변환합니다(Windows Git 경로 출력은 UTF-8).
#[cfg(not(unix))]
pub fn path_from_git_bytes(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}
