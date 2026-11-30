//! 파일 이름 slug(ADR-0077 결정 1, ADR-0147 결정 4).
//!
//! 파일 이름은 표시 이름에서 만든 slug이고 정체성은 파일 안의 StableId입니다. slug는 ASCII 소문자·숫자·`-`만
//! 씁니다. 파일 시스템과 Git 사이의 Unicode 정규화(NFC·NFD) 차이로 같은 이름이 두 경로가 되는 일을 막기 위해
//! 비ASCII 문자는 쓰지 않습니다. 이름에서 slug가 비면 종류 이름을 씁니다.
//!
//! slug가 이름을 다 담지 못하면(slug가 비었거나, 이름에 ASCII가 아닌 문자·숫자가 있어 빠졌으면) 처음부터 StableId
//! SHA-256 앞 12자리를 붙입니다. 그래서 한국어 이름의 항목은 다른 항목이 생겨도 이름이 바뀌지 않고, 두 브랜치가
//! 각각 더한 항목이 같은 경로가 되지 않습니다. 나머지 항목은 같은 폴더에서 slug가 겹칠 때만 겹친 항목 모두에 접미사를
//! 붙입니다. 결과는 모델만의 함수라 같은 모델은 같은 경로가 됩니다.

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_storage::hash::ContentHash;

/// slug 최대 길이(문자).
pub(crate) const MAX_SLUG_CHARS: usize = 64;

/// 표시 이름의 slug. 비면 `fallback`입니다.
pub(crate) fn slug(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            let separator = dash && !out.is_empty();
            if out.len() + 1 + usize::from(separator) > MAX_SLUG_CHARS {
                break;
            }
            if separator {
                out.push('-');
            }
            dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            dash = true;
        }
    }
    if out.is_empty() {
        fallback.to_owned()
    } else {
        out
    }
}

/// slug가 이름을 다 담지 못하는지: slug가 비었거나 이름에 ASCII가 아닌 문자·숫자가 있습니다.
fn lossy(name: &str) -> bool {
    !name.chars().any(|ch| ch.is_ascii_alphanumeric())
        || name
            .chars()
            .any(|ch| ch.is_alphanumeric() && !ch.is_ascii())
}

/// StableId 접미사(SHA-256 앞 12자리 hex).
pub(crate) fn id_suffix(id: StableId) -> String {
    ContentHash::compute(&id.to_bytes()).digest_hex()[..12].to_owned()
}

/// 같은 폴더 항목들의 고유 slug. 이름을 다 담지 못하는 slug와 겹친 slug는 `-<id 접미사>`를 붙입니다.
pub(crate) fn unique_slugs<'a>(
    entries: impl IntoIterator<Item = (StableId, &'a str)>,
    fallback: &str,
) -> BTreeMap<StableId, String> {
    let base: Vec<(StableId, String, bool)> = entries
        .into_iter()
        .map(|(id, name)| (id, slug(name, fallback), lossy(name)))
        .collect();
    // 처음부터 접미사가 붙는 항목은 다른 항목의 이름을 바꾸지 않도록 겹침 수에서 뺍니다.
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, slug, lossy) in &base {
        if !lossy {
            *counts.entry(slug.as_str()).or_default() += 1;
        }
    }
    let mut out: BTreeMap<StableId, String> = base
        .iter()
        .map(|(id, slug, lossy)| {
            let unique = if *lossy || counts[slug.as_str()] > 1 {
                format!("{slug}-{}", id_suffix(*id))
            } else {
                slug.clone()
            };
            (*id, unique)
        })
        .collect();
    // 접미사 없는 이름이 다른 항목의 `<slug>-<접미사>`와 글자까지 같으면(사람이 그렇게 이름 지은 경우) 그 항목에도
    // 접미사를 붙입니다.
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    for name in out.values() {
        *taken.entry(name.clone()).or_default() += 1;
    }
    for (id, slug, lossy) in &base {
        if !*lossy && counts[slug.as_str()] == 1 && taken[slug] > 1 {
            out.insert(*id, format!("{slug}-{}", id_suffix(*id)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_ascii_and_collisions_get_id_suffixes() {
        assert_eq!(slug("Home Screen", "view"), "home-screen");
        assert_eq!(slug("  --Card__v2!! ", "c"), "card-v2");
        assert_eq!(slug("홈 화면", "view"), "view");
        assert_eq!(slug("홈 Home", "view"), "home");
        assert_eq!(slug(&"a".repeat(200), "x").len(), MAX_SLUG_CHARS);
        let a = StableId::new_v7(1, 0, 1);
        let b = StableId::new_v7(2, 0, 2);
        let c = StableId::new_v7(3, 0, 3);
        let slugs = unique_slugs([(a, "Card"), (b, "card"), (c, "Button")], "component");
        assert_eq!(slugs[&c], "button");
        assert_eq!(slugs[&a], format!("card-{}", id_suffix(a)));
        assert_eq!(slugs[&b], format!("card-{}", id_suffix(b)));
        assert_ne!(slugs[&a], slugs[&b]);
    }

    /// ASCII가 아닌 이름은 혼자여도 처음부터 접미사가 붙고, 그런 항목이 더해져도 다른 항목의 이름은 그대로입니다.
    #[test]
    fn lossy_names_are_suffixed_from_the_start() {
        let main = StableId::new_v7(1, 0, 1);
        let settings = StableId::new_v7(2, 0, 2);
        let list = StableId::new_v7(3, 0, 3);
        let view = StableId::new_v7(4, 0, 4);
        let alone = unique_slugs([(settings, "설정")], "view");
        assert_eq!(alone[&settings], format!("view-{}", id_suffix(settings)));
        let mixed = unique_slugs([(settings, "설정 1")], "view");
        assert_eq!(mixed[&settings], format!("1-{}", id_suffix(settings)));
        let emoji = unique_slugs([(settings, "🚀")], "view");
        assert_eq!(emoji[&settings], format!("view-{}", id_suffix(settings)));
        // "View"라는 ASCII 이름은 한국어 이름 View가 있어도 접미사 없이 그대로입니다.
        let before = unique_slugs([(main, "Main"), (view, "View")], "view");
        let after = unique_slugs(
            [
                (main, "Main"),
                (view, "View"),
                (settings, "설정"),
                (list, "목록"),
            ],
            "view",
        );
        assert_eq!(before[&main], after[&main]);
        assert_eq!(before[&view], "view");
        assert_eq!(after[&view], "view");
        assert_ne!(after[&settings], after[&list]);
        // 사람이 접미사 모양으로 지은 이름이 다른 항목의 이름과 글자까지 같으면 그 항목에도 접미사를 붙입니다.
        let forged = format!("view-{}", id_suffix(settings));
        let clash = unique_slugs([(settings, "설정"), (main, forged.as_str())], "view");
        assert_ne!(clash[&settings], clash[&main]);
    }
}
