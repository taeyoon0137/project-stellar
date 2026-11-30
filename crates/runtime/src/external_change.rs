//! 창 base 이후 generation 사슬의 writer 판정 (XXIV.4.6, ADR-0142 결정 5).
//!
//! 창 session이 디스크 current가 자기 base와 다르다는 것을 보면, 그 사이에 쓰인 generation을 **모두** 앱 창이 썼는지
//! 판정합니다. current 하나만 보면 다음 경우를 놓칩니다: 창 B의 base가 g1이고, CLI(`stellar apply`)가 g2를 쓰고, 그 g2를
//! 받아들인 창 A가 g3를 저장했는데 B가 아직 g2를 반영하지 못했습니다(제스처 중·저장 진행 중이라 반영을 미룸). current g3는
//! 앱 창 저장이지만 B의 base와 g3 사이에 외부 writer generation이 있습니다. 이때 두 선택지(XII.7.5)를 보이면
//! "이 창의 버전으로 저장"이 CLI 변경을 덮습니다. 판정은 외부이고 B는 semantic reconciliation(XIII.3.4)으로 갑니다.
//!
//! # 판정
//!
//! [`generation_writer`]는 current에서 base 쪽으로 부모 generation 번호를 따라갑니다.
//!
//! - current를 이 프로세스의 앱 창이 기록하지 않았으면 외부입니다(`writer_provenance`, ADR-0083 결정 2).
//! - 부모 번호가 base 번호와 같으면 부모는 base입니다. base가 current였던 동안 다른 writer가 쓴 generation은 번호가 base보다
//!   크기 때문입니다(저장 잠금 안의 base 비교, XXIV.4.5). 사슬 끝까지 앱 창 기록이면 앱 창입니다.
//! - 부모 번호가 base와 current 사이면, 보존된 manifest 가운데 그 번호를 가진 것이 **정확히 하나**이고 그것을 앱 창이
//!   기록했어야 이어 갑니다. 없거나(GC로 지워짐), 둘 이상이거나(실패한 저장의 고아 manifest), 앱 창 기록이 아니면 외부입니다.
//! - 부모가 없거나 base보다 작거나(이력이 되돌려짐) manifest를 읽지 못하면 외부입니다.
//!
//! 판정을 확신할 수 없으면 외부로 둡니다(fail closed). 외부 판정의 결과는 reconciliation이고, 겹치거나 병합할 수 없으면 그
//! 디스크 관찰값에 한해 다시 두 선택지가 됩니다(ADR-0110 결정 2). 그래서 잘못된 외부 판정은 정보를 잃지 않고, 잘못된 앱 창
//! 판정만 외부 변경을 덮을 수 있습니다.

use std::collections::BTreeMap;
use std::path::Path;

use stellar_project::window_session::{writer_provenance, WriterProvenance};
use stellar_storage::generation::loader::{manifest_path, read_manifest_file};
use stellar_storage::hash::ContentHash;

/// 창이 마지막으로 읽거나 쓴 generation(번호, manifest hash).
pub type BaseGeneration = (u64, ContentHash);

/// manifest 파일 이름(`<algo>-<hex>.starmanifest`)의 hash. 파일 이름 규칙은 storage `manifest_path`가 정하므로, 되돌린
/// hash의 `manifest_path`가 같은 파일을 가리킬 때만 받습니다(규칙이 바뀌면 판정하지 않고 외부로 둠).
fn listed_hash(root: &Path, path: &Path) -> Option<ContentHash> {
    let stem = path.file_name()?.to_str()?.strip_suffix(".starmanifest")?;
    let (algorithm, hex) = stem.split_once('-')?;
    let hash: ContentHash = format!("{algorithm}:{hex}").parse().ok()?;
    (manifest_path(root, &hash) == path).then_some(hash)
}

/// 보존된 manifest의 번호별 hash. 읽지 못한 manifest가 있으면 `None`입니다(그 번호를 확신할 수 없음).
fn generations_by_number(
    root: &Path,
    any: &ContentHash,
) -> Option<BTreeMap<u64, Vec<ContentHash>>> {
    let dir = manifest_path(root, any).parent()?.to_path_buf();
    let mut out: BTreeMap<u64, Vec<ContentHash>> = BTreeMap::new();
    for entry in std::fs::read_dir(&dir).ok()? {
        let path = entry.ok()?.path();
        let Some(hash) = listed_hash(root, &path) else {
            // 임시 파일 등 manifest 이름이 아닌 항목은 건너뜁니다.
            continue;
        };
        let manifest = read_manifest_file(root, &hash).ok()?;
        out.entry(manifest.generation).or_default().push(hash);
    }
    Some(out)
}

/// 창 base(`None`이면 저장한 적 없는 창) 이후 current까지의 generation을 모두 이 프로세스의 앱 창이 썼으면
/// [`WriterProvenance::AppWindow`], 하나라도 아니거나 확신할 수 없으면 [`WriterProvenance::External`]입니다(모듈 문서).
pub fn generation_writer(
    root: &Path,
    base: Option<BaseGeneration>,
    current: &ContentHash,
) -> WriterProvenance {
    let mut hash = *current;
    let mut index: Option<BTreeMap<u64, Vec<ContentHash>>> = None;
    loop {
        if base.is_some_and(|(_, base_hash)| base_hash == hash) {
            return WriterProvenance::AppWindow;
        }
        if writer_provenance(root, &hash) == WriterProvenance::External {
            return WriterProvenance::External;
        }
        let Ok(manifest) = read_manifest_file(root, &hash) else {
            return WriterProvenance::External;
        };
        let parent = match (manifest.parent_generation, base) {
            (None, None) => return WriterProvenance::AppWindow,
            (None, Some(_)) => return WriterProvenance::External,
            (Some(parent), Some((base_number, _))) if parent == base_number => {
                return WriterProvenance::AppWindow
            }
            (Some(parent), Some((base_number, _))) if parent < base_number => {
                return WriterProvenance::External
            }
            (Some(parent), _) => parent,
        };
        if index.is_none() {
            index = generations_by_number(root, current);
        }
        let Some(index) = index.as_ref() else {
            return WriterProvenance::External;
        };
        match index.get(&parent).map(Vec::as_slice) {
            Some([only]) => hash = *only,
            _ => return WriterProvenance::External,
        }
    }
}

#[cfg(test)]
mod tests;
