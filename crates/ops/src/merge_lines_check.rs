//! 줄 병합 결과를 받기 전의 구조 확인(ADR-0153 개정 1).
//!
//! 줄 단위 3-way 병합([`merge_lines`](stellar_semantic_merge::line_merge::merge_lines))은 의미를 모릅니다. 원본
//! 파일은 node·modifier·token 항목마다 같은 줄(`locked`·`kind`·`payload` 아래 키 등)이 반복되므로, 충돌 없이 끝난
//! 결과도 한쪽이 지운 항목 안의 다른 쪽 변경을 이웃 항목으로 옮겨 붙였을 수 있습니다. 일반 Git(histogram)도 같은 결과를
//! 냅니다. 이 확인은 네 파일(base·ours·theirs·결과)을 제한 YAML 값 트리로 읽어, 결과가 두 쪽 변경을 각자 제자리에
//! 그대로 담는지 봅니다.
//!
//! - 값 하나(없음도 값)는 3-way입니다: 두 쪽이 같으면 그 값, 한쪽만 바뀌었으면 그쪽이어야 합니다.
//! - 두 쪽이 다르게 바꾼 값은 셋 다 매핑이면 키별로, 셋 다 목록이면 항목별로 다시 봅니다. 그 밖(scalar를 두 쪽이 다르게
//!   바꿈, 한쪽이 지운 값을 다른 쪽이 바꿈)은 맞지 않음입니다.
//! - 목록 항목의 정체성은 매핑 항목의 `id`·`$ref`·`file-hash`·`document` 키 가운데 처음 있는 것의 값입니다. 모든 항목이
//!   정체성을 가지고 목록 안에서 겹치지 않으면 정체성별로 3-way합니다. scalar 항목만 있고 겹치지 않으면 항목이 있고
//!   없음을 3-way합니다. 결과 목록의 순서는 ours·theirs 각자의 순서를 지켜야 하고, 두 쪽이 따로 더한 항목이 결과의 같은
//!   자리(사이에 base 항목이 없음)에 함께 있으면 앞뒤를 정할 수 없어 맞지 않음입니다. 정체성이 없는 항목이 있는 목록
//!   (`faces`, 위치 번호(`index`)를 쓰는 문단·run 등)은 두 쪽이 모두 바꾸면 맞지 않음입니다.
//! - 의미 단위가 항목 통째인 목록(node 항목의 `bindings`, token set 파일의 `tokens`)은 항목을 한 값으로 3-way합니다. 두 쪽이
//!   같은 binding·token의 다른 줄(속성과 값, 이름과 값)을 바꾸면 맞지 않음입니다. 의미 병합도 같은 binding·token을 두 쪽이
//!   다르게 바꾸면 conflict로 남기기 때문입니다(ADR-0162 결정 5, ADR-0153 결정 3·개정 2).
//!
//! 맞지 않으면 줄 병합 결과를 받지 않습니다(호출자가 의미 병합으로 넘어가거나 conflict로 남김). 이 확인은 파일 하나의
//! 구조만 봅니다. 다른 파일과의 참조(View 목록, 부모, Text style)는 원본 읽기(`decode`)가 확인합니다.
//!
//! 파일 하나만 보면 놓치는 경우가 하나 있습니다. 한쪽이 Frame을 64 KiB 경계나 묶음 경계 너머로 옮기는 편집(ADR-0147)은
//! 이 파일에서 그 node 항목을 빼고 `$ref`를 더하거나(분할), `$ref`를 빼고 node 항목을 들여옵니다(분할 해제). 다른 쪽이
//! 같은 node를 지웠으면 두 쪽이 이 파일에서 같은 항목을 뺀 것으로 보여 줄 병합도 이 확인도 깨끗하지만, 옮긴 쪽의 새
//! 파일 때문에 지운 node가 되살아납니다. [`may_move_across_files`]가 이 꼴을 찾고, 호출자는 줄 병합 결과를 받지
//! 않습니다(ADR-0153 개정 2).

use std::collections::{BTreeSet, HashMap};

use stellar_project::yaml::{load_restricted, YamlValue};

/// 목록 항목의 정체성으로 보는 키(앞에 있는 것이 우선).
const IDENTITY_KEYS: [&str; 4] = ["id", "$ref", "file-hash", "document"];

/// 항목을 통째 한 값으로 3-way하는 목록의 키(모듈 문서).
const ATOMIC_LIST_KEYS: [&str; 2] = ["bindings", "tokens"];

/// View·Frame·묶음 파일의 node 목록 키와 하위 파일 참조 키.
const NODES_KEY: &str = "nodes";
const REF_KEY: &str = "$ref";

/// 줄 병합 결과 `merged`가 base·ours·theirs의 변경을 각자 제자리에 담는지(모듈 문서). 빈 bytes는 파일 없음입니다.
/// 어느 하나라도 UTF-8 제한 YAML로 읽을 수 없으면 `false`입니다.
pub fn keeps_changes_in_place(base: &[u8], ours: &[u8], theirs: &[u8], merged: &[u8]) -> bool {
    if ours == theirs || base == theirs {
        return merged == ours;
    }
    if base == ours {
        return merged == theirs;
    }
    let parse = |bytes: &[u8]| -> Result<Option<YamlValue>, ()> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| ())?;
        load_restricted(text).map(Some).map_err(|_| ())
    };
    let (Ok(b), Ok(o), Ok(t), Ok(m)) = (parse(base), parse(ours), parse(theirs), parse(merged))
    else {
        return false;
    };
    agrees(b.as_ref(), o.as_ref(), t.as_ref(), m.as_ref())
}

/// 한쪽이 이 파일의 `$ref` 목록을 바꿨고(하위 파일·묶음이 생기거나 없어짐), 두 쪽이 이 파일에서 같은 node 항목이나
/// 같은 `$ref` 항목을 뺐는지(모듈 문서). 그러면 한쪽의 이동(분할·분할 해제)과 다른 쪽의 삭제가 겹쳤을 수 있어 이 파일만
/// 보고는 판정할 수 없습니다. 빈 bytes는 파일 없음이고, 읽을 수 없는 쪽이 있으면 `false`입니다(구조 확인이 거름).
pub fn may_move_across_files(base: &[u8], ours: &[u8], theirs: &[u8]) -> bool {
    let entries = |bytes: &[u8]| -> Option<(BTreeSet<String>, BTreeSet<String>)> {
        let mut ids = BTreeSet::new();
        let mut refs = BTreeSet::new();
        if bytes.is_empty() {
            return Some((ids, refs));
        }
        let value = load_restricted(std::str::from_utf8(bytes).ok()?).ok()?;
        if let Some(YamlValue::Sequence(items)) = value.get(NODES_KEY) {
            for item in items {
                if let Some(target) = item.get(REF_KEY).and_then(YamlValue::as_scalar) {
                    refs.insert(target.to_owned());
                } else if let Some(id) = item.get("id").and_then(YamlValue::as_scalar) {
                    ids.insert(id.to_owned());
                }
            }
        }
        Some((ids, refs))
    };
    let (Some((base_ids, base_refs)), Some((ours_ids, ours_refs)), Some((theirs_ids, theirs_refs))) =
        (entries(base), entries(ours), entries(theirs))
    else {
        return false;
    };
    if base_refs == ours_refs && base_refs == theirs_refs {
        return false;
    }
    let removed_by_both =
        |base: &BTreeSet<String>, ours: &BTreeSet<String>, theirs: &BTreeSet<String>| {
            base.iter()
                .any(|entry| !ours.contains(entry) && !theirs.contains(entry))
        };
    removed_by_both(&base_ids, &ours_ids, &theirs_ids)
        || removed_by_both(&base_refs, &ours_refs, &theirs_refs)
}

/// 값 하나의 3-way 확인(모듈 문서).
fn agrees(
    base: Option<&YamlValue>,
    ours: Option<&YamlValue>,
    theirs: Option<&YamlValue>,
    merged: Option<&YamlValue>,
) -> bool {
    if ours == theirs || base == theirs {
        return merged == ours;
    }
    if base == ours {
        return merged == theirs;
    }
    match (base, ours, theirs, merged) {
        (
            Some(YamlValue::Mapping(b)),
            Some(YamlValue::Mapping(o)),
            Some(YamlValue::Mapping(t)),
            Some(YamlValue::Mapping(m)),
        ) => mappings_agree(b, o, t, m),
        (
            Some(YamlValue::Sequence(b)),
            Some(YamlValue::Sequence(o)),
            Some(YamlValue::Sequence(t)),
            Some(YamlValue::Sequence(m)),
        ) => sequences_agree(b, o, t, m, false),
        _ => false,
    }
}

type Pairs = [(YamlValue, YamlValue)];

fn mappings_agree(base: &Pairs, ours: &Pairs, theirs: &Pairs, merged: &Pairs) -> bool {
    let (Some(bi), Some(oi), Some(ti), Some(mi)) = (
        keys_of(base),
        keys_of(ours),
        keys_of(theirs),
        keys_of(merged),
    ) else {
        return false;
    };
    let keys: BTreeSet<&str> = bi
        .keys()
        .chain(oi.keys())
        .chain(ti.keys())
        .chain(mi.keys())
        .copied()
        .collect();
    for key in keys {
        let (b, o, t, m) = (
            value_at(base, &bi, key),
            value_at(ours, &oi, key),
            value_at(theirs, &ti, key),
            value_at(merged, &mi, key),
        );
        let fits = match (b, o, t, m) {
            (
                Some(YamlValue::Sequence(b)),
                Some(YamlValue::Sequence(o)),
                Some(YamlValue::Sequence(t)),
                Some(YamlValue::Sequence(m)),
            ) if ATOMIC_LIST_KEYS.contains(&key) && !(o == t || b == t || b == o) => {
                sequences_agree(b, o, t, m, true)
            }
            _ => agrees(b, o, t, m),
        };
        if !fits {
            return false;
        }
    }
    true
}

/// 값 하나를 쪼개지 않고 3-way합니다: 두 쪽이 같은 값을 다르게 바꿨으면 맞지 않음입니다.
fn agrees_whole(
    base: Option<&YamlValue>,
    ours: Option<&YamlValue>,
    theirs: Option<&YamlValue>,
    merged: Option<&YamlValue>,
) -> bool {
    if ours == theirs || base == theirs {
        return merged == ours;
    }
    if base == ours {
        return merged == theirs;
    }
    false
}

/// 매핑 키 → 위치. 제한 YAML 매핑 키는 scalar이고 겹치지 않습니다(loader가 거부함).
fn keys_of(pairs: &Pairs) -> Option<HashMap<&str, usize>> {
    let mut map = HashMap::with_capacity(pairs.len());
    for (at, (key, _)) in pairs.iter().enumerate() {
        map.insert(key.as_scalar()?, at);
    }
    Some(map)
}

fn value_at<'p>(
    pairs: &'p Pairs,
    index: &HashMap<&str, usize>,
    key: &str,
) -> Option<&'p YamlValue> {
    index.get(key).map(|at| &pairs[*at].1)
}

type Identities<'v> = HashMap<(&'static str, &'v str), usize>;

fn item_at<'p>(
    items: &'p [YamlValue],
    index: &Identities<'_>,
    key: &(&str, &str),
) -> Option<&'p YamlValue> {
    index.get(key).map(|at| &items[*at])
}

/// 목록 항목의 정체성(정체성 키 이름, 값). scalar 항목은 그 값입니다.
fn identity(item: &YamlValue) -> Option<(&'static str, &str)> {
    match item {
        YamlValue::Scalar(value) => Some(("", value)),
        YamlValue::Mapping(_) => IDENTITY_KEYS.iter().find_map(|key| {
            item.get(key)
                .and_then(YamlValue::as_scalar)
                .map(|value| (*key, value))
        }),
        YamlValue::Sequence(_) => None,
    }
}

/// 목록의 정체성 → 위치. 정체성이 없는 항목이 있거나 겹치면 `None`입니다.
fn identities(items: &[YamlValue]) -> Option<Identities<'_>> {
    let mut map = HashMap::with_capacity(items.len());
    for (at, item) in items.iter().enumerate() {
        if map.insert(identity(item)?, at).is_some() {
            return None;
        }
    }
    Some(map)
}

/// 목록의 3-way 확인(모듈 문서). `whole`이면 항목을 쪼개지 않고 한 값으로 봅니다.
fn sequences_agree(
    base: &[YamlValue],
    ours: &[YamlValue],
    theirs: &[YamlValue],
    merged: &[YamlValue],
    whole: bool,
) -> bool {
    let (Some(bi), Some(oi), Some(ti), Some(mi)) = (
        identities(base),
        identities(ours),
        identities(theirs),
        identities(merged),
    ) else {
        return false;
    };
    let keys: BTreeSet<&(&str, &str)> = bi
        .keys()
        .chain(oi.keys())
        .chain(ti.keys())
        .chain(mi.keys())
        .collect();
    let check = if whole { agrees_whole } else { agrees };
    let items_agree = keys.into_iter().all(|key| {
        check(
            item_at(base, &bi, key),
            item_at(ours, &oi, key),
            item_at(theirs, &ti, key),
            item_at(merged, &mi, key),
        )
    });
    // 결과 순서가 각 쪽의 순서를 지키는지: 결과에 남은 항목의 결과 안 위치가 그쪽 순서대로 늘어나야 합니다.
    let keeps_order = |side: &[YamlValue]| {
        let mut last = None;
        side.iter().all(|item| {
            let Some(at) = identity(item).and_then(|key| mi.get(&key)) else {
                return true;
            };
            let ordered = last.is_none_or(|last| last < *at);
            last = Some(*at);
            ordered
        })
    };
    items_agree
        && keeps_order(ours)
        && keeps_order(theirs)
        && insertions_apart(&bi, &oi, &ti, merged)
}

/// 두 쪽이 따로 더한 항목이 결과의 같은 자리(사이에 base 항목이 없음)에 함께 있지 않은지. 함께 있으면 두 쪽 순서가
/// 그 둘의 앞뒤를 정하지 않으므로 받지 않습니다(예: id 순서 목록에서 두 쪽이 더한 node의 앞뒤가 바뀜).
fn insertions_apart(
    base: &Identities<'_>,
    ours: &Identities<'_>,
    theirs: &Identities<'_>,
    merged: &[YamlValue],
) -> bool {
    let (mut from_ours, mut from_theirs) = (false, false);
    for item in merged {
        let Some(key) = identity(item) else {
            return false;
        };
        if base.contains_key(&key) {
            (from_ours, from_theirs) = (false, false);
            continue;
        }
        match (ours.contains_key(&key), theirs.contains_key(&key)) {
            (true, false) => from_ours = true,
            (false, true) => from_theirs = true,
            _ => {}
        }
        if from_ours && from_theirs {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[path = "merge_lines_check_tests.rs"]
mod tests;
