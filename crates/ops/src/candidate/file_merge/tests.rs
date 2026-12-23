use super::*;
use std::path::PathBuf;

use stellar_project::document_io::component_source::{create, resize, ComponentSource};
use stellar_semantic_diff::core_types::value::Size2;
use stellar_storage::hash::ContentHash;

const A: &str = "0195c530-3acd-7bc1-8414-c213f61cb965";
const AR: &str = "0195c530-3acd-7bc1-8414-c213f61cb966";

/// 폴더 하나에 Card 컴포넌트(90x60)를 만들고 (프로젝트 상대 경로, 파일 경로)를 돌려줍니다.
pub(crate) fn card(dir: &Path) -> (PathBuf, PathBuf) {
    let folder = dir.join("design/components");
    std::fs::create_dir_all(&folder).unwrap();
    let source =
        ComponentSource::new(A.parse().unwrap(), "Card".into(), AR.parse().unwrap()).unwrap();
    let (path, hash) = create(&folder, &source).unwrap();
    resize(&path, hash, Size2::new(90.0, 60.0).unwrap()).unwrap();
    let relative = path.strip_prefix(dir).unwrap().to_path_buf();
    (relative, path)
}

/// 폭·높이를 바꾼 bytes를 얻고 파일은 원래대로 둡니다.
pub(crate) fn resized(path: &Path, width: f32, height: f32) -> Vec<u8> {
    let before = std::fs::read(path).unwrap();
    let size = Size2::new(width, height).unwrap();
    resize(path, ContentHash::compute(&before), size).unwrap();
    let after = std::fs::read(path).unwrap();
    std::fs::write(path, before).unwrap();
    after
}
