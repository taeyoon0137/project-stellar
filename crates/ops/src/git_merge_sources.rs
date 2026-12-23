//! merge driver가 맡는 컴포넌트 interface·추가 root 문서 원본의 3-way 의미 병합 (ADR-0145 결정 4).
//!
//! 텍스트 원본 병합([`crate::merge_text`])은 첫 문서·View·catalog·Context·token 파일을, 컴포넌트 원본 병합
//! ([`crate::candidate::file_merge`])은 정의 파일을 맡습니다. 이 모듈은 ADR-0131이 더한 나머지 원본 파일을 맡습니다.
//! Git merge driver는 한 경로의 세 bytes만 받고 그때 작업 트리는 merge 전 ours이므로, 나머지 원본 파일은 작업 트리
//! 것을 세 쪽 공통 문맥으로 씁니다(텍스트 원본 병합과 같은 규칙).
//!
//! | 경로 | 병합 |
//! |---|---|
//! | `design/documents/<slug>/**.stellar.yaml` | 그 문서 폴더만 원본 파일 집합으로 보고 텍스트 원본 병합([`merge_text_file`])을 그대로 씁니다. 첫 문서와 같은 codec이라 문서 레코드·Context가 semantic snapshot 엔진으로 병합됩니다(문서별 의미 병합). |
//! | `design/documents.stellar.yaml` | 문서 경로 목록의 3-way: 한쪽이 지운 문서는 빼고 한쪽이 더한 문서는 더합니다. 두 쪽이 서로 다르게 순서를 바꿨으면 병합하지 않습니다. |
//! | `design/interfaces/<이름>.stellar.yaml` | Property·Slot·action·상태 변수·transition을 id별로 3-way합니다. 같은 id를 두 쪽이 다르게 바꿨거나 선언 순서를 서로 다르게 바꿨으면 병합하지 않습니다. 결과는 작업 트리 정의와 함께 원본 reader(library 검증)를 통과해야 하고, 원본 encoder가 다시 쓴 canonical bytes가 결과입니다. |
//!
//! 세 쪽 중 두 쪽이 같으면(한쪽만 바뀜) 해석하지 않고 바뀐 쪽을 받습니다. 목록·interface 병합이 병합하지 못하면(같은
//! member의 서로 다른 줄을 두 쪽이 바꿈, 작업 트리 문맥과 맞지 않음 등) 줄 단위 3-way 병합이 충돌 없고 두 쪽 변경을
//! 각자 제자리에 담을 때(구조 확인, [`checked_line_merge`]) 그 결과를 받습니다(driver가 없을 때 Git이 쓰는 bytes,
//! ADR-0153 결정 1·개정 1). interface는 그 결과가 작업 트리 문맥과 함께 원본 reader도 통과해야 합니다(세 쪽이 모두
//! 문맥과 함께 읽힐 때, ADR-0161 개정). 아니면 오류이고 Git이 conflict로 남깁니다. 이 모듈은 파일을 쓰지 않습니다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use stellar_project::document_io::source_v4::{documents, interface, project};
use stellar_project::yaml::{load_restricted, write_canonical_checked, YamlValue};

use crate::candidate::file_merge::FileMergeOutcome;
use crate::core_types::ids::StableId;
use crate::core_types::reference::ComponentRef;
use crate::merge_text::{
    checked_line_merge, design_relative, library_files, library_reads_with, merge_text_file,
    reads_leniently_with, Files, TextMergeError,
};

/// merge driver 등록이 `.gitattributes`에 더하는 경로 pattern([`is_unit_source_path`]와 같은 집합).
pub const ATTRIBUTE_PATTERNS: [&str; 3] = [
    "design/interfaces/*.stellar.yaml",
    "design/documents.stellar.yaml",
    "design/documents/**/*.stellar.yaml",
];

/// interface 파일의 section(쓰는 순서). 값이 `true`면 선언 순서가 의미이고, `false`면 id 순서입니다.
const INTERFACE_SECTIONS: [(&str, bool); 5] = [
    ("properties", true),
    ("slots", true),
    ("actions", false),
    ("variables", false),
    ("transitions", true),
];

/// `design/` 기준 경로가 이 모듈이 맡는 원본인지.
fn is_unit_relative(relative: &str) -> bool {
    interface::is_interface_path(relative) || documents::is_documents_path(relative)
}

/// 프로젝트 기준 `path`가 이 모듈이 병합하는 원본(interface·추가 root 문서 목록·문서 폴더 파일)인지.
pub fn is_unit_source_path(path: &Path) -> bool {
    design_relative(path).is_some_and(|relative| is_unit_relative(&relative))
}

/// Git merge driver 한 경로(`relative`, `design/` 기준)의 세 bytes를 병합합니다. 이 모듈이 맡지 않는 경로는 텍스트
/// 원본 병합([`merge_text_file`])으로 보냅니다. `context`는 작업 트리의 원본 파일 집합입니다. 빈 bytes는 그쪽에 파일이
/// 없음입니다.
pub fn merge_source_file(
    context: &Files,
    relative: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
) -> Result<FileMergeOutcome, TextMergeError> {
    if !is_unit_relative(relative) {
        return merge_text_file(context, relative, base, ours, theirs);
    }
    if let Some(taken) = one_side_changed(base, ours, theirs) {
        return Ok(outcome(taken.to_vec()));
    }
    if relative == documents::DOCUMENTS_PATH {
        return or_clean_lines(
            merge_documents_list(base, ours, theirs),
            base,
            ours,
            theirs,
            |_| true,
        );
    }
    if let Some(rest) = relative.strip_prefix(documents::DOCUMENTS_DIR) {
        let (slug, inner) = rest
            .split_once('/')
            .ok_or_else(|| decode_error("input", "추가 root 문서 경로 형식".into()))?;
        let folder = format!("{}{slug}/", documents::DOCUMENTS_DIR);
        let sub: Files = context
            .iter()
            .filter_map(|(path, text)| {
                path.strip_prefix(&folder)
                    .map(|rest| (rest.to_owned(), text.clone()))
            })
            .collect();
        return merge_text_file(&sub, inner, base, ours, theirs);
    }
    // interface 줄 병합 결과는 작업 트리 문맥과 함께 원본 reader를 통과해야 받습니다. 줄 병합은 표기를 모르므로 옛 hex
    // 표기(schema 4)와 식 문장(schema 5)이 섞인 결과(머리 "5"에 hex 항목)를 깨끗이 낼 수 있기 때문입니다(ADR-0161). 세 쪽
    // 중 하나라도 문맥과 함께 읽히지 않으면(작업 트리에 없는 다른 쪽 정의를 참조하는 등) 결과가 문맥에 없는 대상만 빼고
    // 읽힐 때 받습니다([`merge_text_file`]과 같은 규칙, ADR-0153 개정 3: 결과 자체의 오류는 받지 않음).
    //
    // 판정은 결과와 세 쪽, 최대 네 bytes를 봅니다. 프로젝트 해석은 interface 파일을 뺀 문맥으로 한 번만 하고, bytes마다
    // library 파일만 다시 읽습니다(`decode`의 library 밖 단계는 interface 파일에 기대지 않음, ADR-0164 결정 9). 고치기
    // 전에는 bytes마다 프로젝트 전체를 해석해 큰 프로젝트에서 수 초가 걸렸습니다.
    let rest = std::cell::OnceCell::new();
    let library = std::cell::OnceCell::new();
    let readable = |bytes: &[u8]| {
        *rest.get_or_init(|| {
            let mut files = context.clone();
            files.retain(|path, _| !interface::is_interface_path(path));
            project::decode(&files).is_ok()
        }) && library_reads_with(
            library.get_or_init(|| library_files(context)),
            relative,
            bytes,
        )
    };
    or_clean_lines(
        merge_interface(context, relative, base, ours, theirs),
        base,
        ours,
        theirs,
        |merged| {
            merged.is_empty()
                || readable(merged)
                || (![base, ours, theirs].into_iter().all(readable)
                    && reads_leniently_with(context, relative, merged))
        },
    )
}

/// 목록·interface 병합이 실패하면 구조 확인을 통과하고 `accepts`가 받는 줄 병합 결과로 물러섭니다(모듈 문서). 아니면
/// 원래 오류입니다.
fn or_clean_lines(
    merged: Result<FileMergeOutcome, TextMergeError>,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    accepts: impl Fn(&[u8]) -> bool,
) -> Result<FileMergeOutcome, TextMergeError> {
    merged.or_else(|error| match checked_line_merge(base, ours, theirs) {
        Some(bytes) if accepts(&bytes) => Ok(outcome(bytes)),
        _ => Err(error),
    })
}

/// 두 쪽이 같으면 남은 쪽(한쪽만 바뀜)입니다.
fn one_side_changed<'a>(base: &'a [u8], ours: &'a [u8], theirs: &'a [u8]) -> Option<&'a [u8]> {
    if ours == theirs || base == theirs {
        Some(ours)
    } else if base == ours {
        Some(theirs)
    } else {
        None
    }
}

fn outcome(bytes: Vec<u8>) -> FileMergeOutcome {
    if bytes.is_empty() {
        FileMergeOutcome::Deleted
    } else {
        FileMergeOutcome::Merged(bytes)
    }
}

fn decode_error(side: &'static str, reason: String) -> TextMergeError {
    TextMergeError::Decode { side, reason }
}

/// 한쪽 bytes의 제한 YAML 값. 빈 bytes는 `None`(파일 없음)입니다.
fn yaml(side: &'static str, bytes: &[u8]) -> Result<Option<YamlValue>, TextMergeError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| decode_error(side, "UTF-8이 아닌 텍스트 원본".into()))?;
    load_restricted(text)
        .map(Some)
        .map_err(|e| decode_error(side, e.to_string()))
}

fn field_text<'a>(value: &'a YamlValue, key: &str) -> Option<&'a str> {
    value.get(key).and_then(YamlValue::as_scalar)
}

/// 순서 있는 목록의 3-way(모듈 문서). `merged`는 id별 3-way 결과에 남은 항목입니다. 한쪽만 순서를 바꿨으면 그 순서를,
/// 둘 다 바꿨으면 같을 때만 받습니다.
fn merge_order<K: Ord + Clone>(
    base: &[K],
    ours: &[K],
    theirs: &[K],
    merged: &BTreeSet<K>,
) -> Option<Vec<K>> {
    let relative = |order: &[K], keep: &BTreeSet<K>| -> Vec<K> {
        order
            .iter()
            .filter(|k| keep.contains(*k))
            .cloned()
            .collect()
    };
    let common: BTreeSet<K> = base
        .iter()
        .filter(|k| ours.contains(k) && theirs.contains(k))
        .cloned()
        .collect();
    let base_order = relative(base, &common);
    let ours_order = relative(ours, &common);
    let theirs_order = relative(theirs, &common);
    let (primary, secondary) = if ours_order == base_order {
        (theirs, ours)
    } else if theirs_order == base_order || theirs_order == ours_order {
        (ours, theirs)
    } else {
        return None;
    };
    let mut out: Vec<K> = primary
        .iter()
        .filter(|k| merged.contains(*k))
        .cloned()
        .collect();
    // 다른 쪽에만 있는 항목은 그쪽 바로 앞 항목 뒤에 둡니다(앞 항목이 없으면 맨 앞).
    for (index, key) in secondary.iter().enumerate() {
        if !merged.contains(key) || out.contains(key) {
            continue;
        }
        let at = secondary[..index]
            .iter()
            .rev()
            .find_map(|previous| out.iter().position(|k| k == previous))
            .map_or(0, |position| position + 1);
        out.insert(at, key.clone());
    }
    Some(out)
}

/// 추가 root 문서 목록 파일의 3-way.
fn merge_documents_list(
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
) -> Result<FileMergeOutcome, TextMergeError> {
    let list = |side: &'static str,
                bytes: &[u8]|
     -> Result<(Option<YamlValue>, Vec<String>), TextMergeError> {
        let Some(value) = yaml(side, bytes)? else {
            return Ok((None, Vec::new()));
        };
        if field_text(&value, "format") != Some(documents::DOCUMENTS_FORMAT) {
            return Err(decode_error(side, "추가 root 문서 목록 형식".into()));
        }
        let entries = value
            .get("documents")
            .and_then(YamlValue::as_sequence)
            .ok_or_else(|| decode_error(side, "documents는 sequence여야 합니다".into()))?
            .iter()
            .map(|entry| {
                entry
                    .as_scalar()
                    .map(str::to_owned)
                    .ok_or_else(|| decode_error(side, "문서 경로는 문자열이어야 합니다".into()))
            })
            .collect::<Result<Vec<String>, TextMergeError>>()?;
        Ok((Some(value), entries))
    };
    let (_, base_list) = list("base", base)?;
    let (ours_value, ours_list) = list("ours", ours)?;
    let (theirs_value, theirs_list) = list("theirs", theirs)?;
    let in_list = |list: &[String], key: &String| list.contains(key);
    let merged: BTreeSet<String> = base_list
        .iter()
        .chain(&ours_list)
        .chain(&theirs_list)
        .filter(|key| {
            let (b, o, t) = (
                in_list(&base_list, key),
                in_list(&ours_list, key),
                in_list(&theirs_list, key),
            );
            // 있음/없음의 3-way: 한쪽만 바꿨으면 그쪽, 같으면 그 값.
            if o == t || t == b {
                o
            } else {
                t
            }
        })
        .cloned()
        .collect();
    let order = merge_order(&base_list, &ours_list, &theirs_list, &merged).ok_or(
        TextMergeError::Library {
            unit: "documents-order",
        },
    )?;
    if order.is_empty() {
        return Ok(FileMergeOutcome::Deleted);
    }
    let template = ours_value
        .or(theirs_value)
        .ok_or_else(|| decode_error("input", "추가 root 문서 목록이 없습니다".into()))?;
    let YamlValue::Mapping(entries) = template else {
        return Err(decode_error(
            "input",
            "추가 root 문서 목록은 mapping이어야 합니다".into(),
        ));
    };
    let entries = entries
        .into_iter()
        .map(|(key, value)| {
            if key.as_scalar() == Some("documents") {
                (
                    key,
                    YamlValue::Sequence(order.iter().cloned().map(YamlValue::scalar).collect()),
                )
            } else {
                (key, value)
            }
        })
        .collect();
    let text = write_canonical_checked(&YamlValue::Mapping(entries))
        .map_err(|e| TextMergeError::Encode(e.to_string()))?;
    Ok(FileMergeOutcome::Merged(text.into_bytes()))
}

/// interface section 하나: id 목록(파일 순서)과 id → 항목.
fn section(
    side: &'static str,
    value: Option<&YamlValue>,
    key: &str,
) -> Result<(Vec<String>, BTreeMap<String, YamlValue>), TextMergeError> {
    let mut order = Vec::new();
    let mut items = BTreeMap::new();
    let Some(value) = value else {
        return Ok((order, items));
    };
    let list = value
        .get(key)
        .and_then(YamlValue::as_sequence)
        .ok_or_else(|| decode_error(side, format!("interface {key}는 sequence여야 합니다")))?;
    for item in list {
        let id = field_text(item, "id")
            .ok_or_else(|| decode_error(side, format!("interface {key} 항목에 id가 없습니다")))?;
        if items.insert(id.to_owned(), item.clone()).is_some() {
            return Err(decode_error(side, format!("interface {key} id가 겹칩니다")));
        }
        order.push(id.to_owned());
    }
    Ok((order, items))
}

/// 컴포넌트 interface 파일의 member 단위 3-way(모듈 문서).
fn merge_interface(
    context: &Files,
    relative: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
) -> Result<FileMergeOutcome, TextMergeError> {
    let sides = [
        ("base", yaml("base", base)?),
        ("ours", yaml("ours", ours)?),
        ("theirs", yaml("theirs", theirs)?),
    ];
    let mut component = None;
    for (side, value) in &sides {
        let Some(value) = value else { continue };
        if field_text(value, "format") != Some(interface::INTERFACE_FORMAT) {
            return Err(decode_error(side, "interface 형식".into()));
        }
        let id = field_text(value, "component")
            .ok_or_else(|| decode_error(side, "interface component가 없습니다".into()))?;
        match component {
            None => component = Some(id.to_owned()),
            Some(ref known) if known == id => {}
            Some(_) => return Err(TextMergeError::Library { unit: "interface" }),
        }
    }
    let component =
        component.ok_or_else(|| decode_error("input", "interface가 없습니다".into()))?;
    let template = sides[1]
        .1
        .clone()
        .or_else(|| sides[2].1.clone())
        .or_else(|| sides[0].1.clone())
        .expect("component가 있으면 한쪽 값이 있음");
    let mut merged_sections = Vec::new();
    for (key, ordered) in INTERFACE_SECTIONS {
        let (base_order, base_items) = section("base", sides[0].1.as_ref(), key)?;
        let (ours_order, ours_items) = section("ours", sides[1].1.as_ref(), key)?;
        let (theirs_order, theirs_items) = section("theirs", sides[2].1.as_ref(), key)?;
        let mut items = BTreeMap::new();
        let ids: BTreeSet<&String> = base_items
            .keys()
            .chain(ours_items.keys())
            .chain(theirs_items.keys())
            .collect();
        for id in ids {
            let (b, o, t) = (base_items.get(id), ours_items.get(id), theirs_items.get(id));
            let taken = if o == t || t == b {
                o
            } else if o == b {
                t
            } else {
                return Err(TextMergeError::Library { unit: "interface" });
            };
            if let Some(item) = taken {
                items.insert(id.clone(), item.clone());
            }
        }
        let kept: BTreeSet<String> = items.keys().cloned().collect();
        let order = if ordered {
            merge_order(&base_order, &ours_order, &theirs_order, &kept).ok_or(
                TextMergeError::Library {
                    unit: "interface-order",
                },
            )?
        } else {
            // id 순서 section은 StableId 순서입니다.
            let mut ids: Vec<(StableId, String)> = kept
                .iter()
                .map(|id| {
                    id.parse::<StableId>()
                        .map(|stable| (stable, id.clone()))
                        .map_err(|_| decode_error("input", format!("interface {key} id 형식")))
                })
                .collect::<Result<_, _>>()?;
            ids.sort();
            ids.into_iter().map(|(_, id)| id).collect()
        };
        merged_sections.push((
            key,
            YamlValue::Sequence(order.iter().map(|id| items[id].clone()).collect()),
        ));
    }
    // 모든 member가 빠졌으면 interface 파일이 없는 상태입니다(빈 interface는 쓰지 않음).
    if merged_sections
        .iter()
        .all(|(_, value)| value.as_sequence().is_some_and(<[YamlValue]>::is_empty))
    {
        return Ok(FileMergeOutcome::Deleted);
    }
    let YamlValue::Mapping(entries) = template else {
        return Err(decode_error(
            "input",
            "interface는 mapping이어야 합니다".into(),
        ));
    };
    let entries: Vec<(YamlValue, YamlValue)> = entries
        .into_iter()
        .filter(|(key, _)| {
            !INTERFACE_SECTIONS
                .iter()
                .any(|(section, _)| key.as_scalar() == Some(section))
        })
        .chain(
            merged_sections
                .into_iter()
                .map(|(key, value)| (YamlValue::scalar(key), value)),
        )
        .collect();
    let text = write_canonical_checked(&YamlValue::Mapping(entries))
        .map_err(|e| TextMergeError::Encode(e.to_string()))?;
    // 작업 트리 정의와 함께 원본 reader(library 검증)를 통과해야 하고, 결과는 원본 encoder의 canonical bytes입니다.
    let mut files = context.clone();
    files.insert(relative.to_owned(), text);
    let project =
        project::decode(&files).map_err(|e| TextMergeError::Encode(format!("{relative}: {e}")))?;
    let id: StableId = component
        .parse()
        .map_err(|_| decode_error("input", "interface component id 형식".into()))?;
    let entry = project
        .components
        .get(ComponentRef::new(id))
        .ok_or_else(|| TextMergeError::Encode(format!("{relative}: 컴포넌트 정의가 없습니다")))?;
    match interface::encode(entry).map_err(|e| TextMergeError::Encode(e.to_string()))? {
        Some(canonical) => Ok(FileMergeOutcome::Merged(canonical.into_bytes())),
        None => Ok(FileMergeOutcome::Deleted),
    }
}
