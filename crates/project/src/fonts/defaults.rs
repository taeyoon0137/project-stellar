//! Default font chain shared by the canvas and saved View layout.
//! Only platform fonts are loaded here. Project assets require the project's parser policy.
use std::path::Path;
use std::sync::OnceLock;

use stellar_core_types::font::{FontFaceRef, FontFileHash, FontSource};
use stellar_text::shaping::FontFace;

/// macOS 기본 chain(PostScript 이름, 순서대로 시도). Latin, 한글, 일본어 가나·한자를 덮습니다.
#[cfg(target_os = "macos")]
const DEFAULT_CHAIN: [&str; 3] = ["Helvetica", "AppleGothic", "HiraginoSans-W3"];

/// 기본 chain 파일 하나의 상한. 이보다 큰 파일은 건너뜁니다.
const MAX_DEFAULT_FILE_BYTES: u64 = 64 * 1024 * 1024;

static DEFAULT_FACES: OnceLock<Vec<(FontFaceRef, FontFace)>> = OnceLock::new();

/// Return the platform faces if the background loader has finished.
pub fn loaded_faces() -> Option<&'static [(FontFaceRef, FontFace)]> {
    DEFAULT_FACES.get().map(Vec::as_slice)
}

/// 기본 chain을 한 번만 읽습니다. 다른 thread가 읽는 중이면 끝날 때까지 기다립니다.
pub fn default_faces() -> &'static [(FontFaceRef, FontFace)] {
    DEFAULT_FACES.get_or_init(load_default_faces)
}

#[cfg(target_os = "macos")]
fn load_default_faces() -> Vec<(FontFaceRef, FontFace)> {
    let locator = super::system_macos::CoreTextFontLocator::new();
    DEFAULT_CHAIN
        .iter()
        .filter_map(|name| {
            let path = locator.locate_postscript_name(name)?;
            load_system_face(&path, name)
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn load_default_faces() -> Vec<(FontFaceRef, FontFace)> {
    Vec::new()
}

/// 파일을 한 번 읽어 hash·face index·shaping face를 같은 bytes에서 구합니다.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn load_system_face(path: &Path, postscript: &str) -> Option<(FontFaceRef, FontFace)> {
    if std::fs::metadata(path).ok()?.len() > MAX_DEFAULT_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let info =
        super::sfnt::read_font_file(&mut std::io::Cursor::new(&bytes), bytes.len() as u64).ok()?;
    let index = info
        .faces
        .iter()
        .position(|f| f.names.postscript() == Some(postscript))?;
    let index = u32::try_from(index).ok()?;
    let hash = stellar_storage::hash::ContentHash::compute(&bytes);
    let reference = FontFaceRef::new(
        FontSource::System,
        FontFileHash::from_sha256_digest(*hash.digest()),
        index,
        Vec::new(),
    );
    let face = FontFace::from_bytes(bytes, index).ok()?;
    Some((reference, face))
}
