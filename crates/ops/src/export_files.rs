//! 생성 코드 파일 집합과 출력 디렉터리 쓰기 (XXII.5.3, ADR-0142 결정 3).
//!
//! `stellar export web|styles|swiftui|appkit|compose --out-dir <디렉터리>`가 쓰는 경로입니다. 생성 내용은 JSON 결과와 같은
//! ops 함수(`web_frame::export_web_frame_node`, `export_css::export_react_native`, `export_native::export_native`)가
//! 만들고, 이 module은 그 내용을 codegen 생성 파일 집합([`GeneratedFiles`], XXII.5.1)에 넣어 출력 디렉터리에 씁니다.
//!
//! - **머리 경고**: [`GeneratedFiles::insert`]가 파일마다 첫 줄(HTML은 doctype 다음 줄)에 형식별 주석으로
//!   [`GENERATED_NOTICE`]를 붙입니다. "직접 고친 내용은 다음 생성 때 사라지고 Stellar로 가져오지 않습니다"는 뜻입니다.
//! - **단방향**: Stellar 문서가 원본입니다(아키텍처 §17.3). 생성 파일을 읽어 문서로 되돌리는 명령·함수는 없습니다.
//! - **쓰기**: [`export_web_write::replace_directory`](XXII.5.2)입니다. 출력 디렉터리가 없거나 비었거나 이전 생성
//!   manifest 목록 파일만 있을 때만 임시 디렉터리 교체로 씁니다. 목록 밖 사용자 파일이 있으면 아무것도 바꾸지 않습니다.
//! - 오류 진단이 있으면 파일 집합은 비고 아무것도 쓰지 않습니다.
//!
//! | 대상 | 파일 |
//! |---|---|
//! | `web` | `index.html`(고정 Free Frame HTML+CSS, `export-web`과 같은 문서) |
//! | `react-native` | `styles.js`(`StyleSheet.create` 모듈) |
//! | `swiftui`·`appkit` | `StellarView.swift` |
//! | `compose` | `stellar/generated/StellarView.kt` |

use std::path::Path;

pub use stellar_codegen::output::GENERATED_NOTICE;
use stellar_codegen::output::{GeneratedFiles, OutputError};

use crate::core_types::ids::StableId;
use crate::export_css::export_react_native;
use crate::export_native::{export_native, NativeTarget};
use crate::export_web_write::{replace_directory, WriteError, WriteReport};
use crate::revision::ProjectRevision;
use crate::snapshot::ProjectSnapshot;
use crate::web_frame::{export_web_frame_node, HtmlDiagnostic, HtmlError};

/// Web 출력 파일 이름.
pub const WEB_FILE: &str = "index.html";
/// React Native 출력 파일 이름.
pub const REACT_NATIVE_FILE: &str = "styles.js";

/// 생성 코드 대상.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeTarget {
    /// 고정 Free Frame HTML+CSS.
    Web,
    /// React Native `StyleSheet` 모듈.
    ReactNative,
    /// SwiftUI·AppKit·Compose.
    Native(NativeTarget),
}

impl CodeTarget {
    /// 출력 이름.
    pub fn name(self) -> &'static str {
        match self {
            CodeTarget::Web => "web",
            CodeTarget::ReactNative => "react-native",
            CodeTarget::Native(target) => target.name(),
        }
    }

    /// 생성 파일 경로.
    pub fn file_path(self) -> String {
        match self {
            CodeTarget::Web => WEB_FILE.to_string(),
            CodeTarget::ReactNative => REACT_NATIVE_FILE.to_string(),
            CodeTarget::Native(target) => target.file_path(),
        }
    }
}

/// 생성 파일 집합과 진단.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeFiles {
    /// 열린 저장 generation.
    pub revision: ProjectRevision,
    /// 투영 root.
    pub root_frame: StableId,
    /// 대상.
    pub target: CodeTarget,
    /// 생성 파일(오류 진단이 있으면 빈 집합).
    pub files: GeneratedFiles,
    /// 진단(JSON 결과와 같은 목록).
    pub diagnostics: Vec<HtmlDiagnostic>,
}

impl CodeFiles {
    /// 오류 진단이 없는지.
    pub fn exported(&self) -> bool {
        !self.files.is_empty() && !self.diagnostics.iter().any(|d| d.error)
    }
}

/// 생성 파일 집합 오류.
#[derive(Debug)]
pub enum CodeFilesError {
    /// 입력을 읽거나 찾지 못했습니다.
    Input(HtmlError),
    /// 생성 파일 집합 규칙 위반(경로·형식).
    Output(OutputError),
}

impl std::fmt::Display for CodeFilesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodeFilesError::Input(error) => write!(f, "{error}"),
            CodeFilesError::Output(error) => write!(f, "생성 파일 집합 오류: {error:?}"),
        }
    }
}

impl std::error::Error for CodeFilesError {}

/// 저장 View(또는 그 안 Frame 하나)를 대상의 생성 파일 집합으로 만듭니다. 쓰지 않습니다.
pub fn code_files(
    snapshot: &ProjectSnapshot,
    document: StableId,
    view: StableId,
    frame: impl Into<crate::web_frame::FrameSelection>,
    target: CodeTarget,
) -> Result<CodeFiles, CodeFilesError> {
    let (revision, root_frame, source, diagnostics) = match target {
        CodeTarget::Web => {
            let web = export_web_frame_node(snapshot, document, view, frame)
                .map_err(CodeFilesError::Input)?;
            (web.revision, web.root_frame, web.html, web.diagnostics)
        }
        CodeTarget::ReactNative => {
            let rn = export_react_native(snapshot, document, view, frame)
                .map_err(CodeFilesError::Input)?;
            let mut diagnostics = rn.web.diagnostics;
            diagnostics.extend(rn.diagnostics);
            (rn.web.revision, rn.web.root_frame, rn.source, diagnostics)
        }
        CodeTarget::Native(native) => {
            let export = export_native(snapshot, document, view, frame, native)
                .map_err(CodeFilesError::Input)?;
            (
                export.revision,
                export.root_frame,
                export.source,
                export.diagnostics,
            )
        }
    };
    let mut files = GeneratedFiles::new();
    if !diagnostics.iter().any(|d| d.error) {
        if let Some(source) = source {
            files
                .insert(&target.file_path(), &source)
                .map_err(CodeFilesError::Output)?;
        }
    }
    Ok(CodeFiles {
        revision,
        root_frame,
        target,
        files,
        diagnostics,
    })
}

/// 생성 파일 집합을 출력 디렉터리에 씁니다([`replace_directory`]: 사용자 파일이 있으면 바꾸지 않음).
pub fn write_code_files(out_dir: &Path, files: &GeneratedFiles) -> Result<WriteReport, WriteError> {
    replace_directory(out_dir, files)
}
