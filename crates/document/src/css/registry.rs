//! 속성 registry 통합 view (IX.11.2·IX.11.3).
//!
//! 종류별 registry(Frame `frame_metadata`, Modifier `modifier_metadata`, Shape·Path·Text·Image
//! `payload_metadata`)를 범위([`PropertyScope`])와 함께 한 목록으로 읽습니다. CLI·MCP·codegen·텍스트 원본이
//! 속성 이름과 CSS 매핑을 여기서 읽고, semantic diff 표시 문자열도 같은 이름을 씁니다.
//!
//! [`snapshot_text`]는 registry 전체를 결정론적 텍스트로 냅니다. golden(`registry_snapshot.txt`)과 속성 모델
//! 표(`docs/design/property_model.md` 5장·9장)가 이 텍스트와 맞는지 test가 확인합니다.

use stellar_core_types::property::{PropertyKey, PropertyNameRegistry};

use super::mapping::CssMapping;
use crate::frame_metadata::FRAME_PROPERTIES;
use crate::modifier_metadata::MODIFIER_PROPERTIES;
use crate::payload_metadata::{
    PayloadPropertyMetadata, IMAGE_PROPERTIES, NODE_PROPERTIES, PATH_PROPERTIES, SHAPE_PROPERTIES,
    TEXT_PROPERTIES,
};

/// 속성이 속한 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PropertyScope {
    /// 모든 node의 공통 필드(`0x00xx`).
    Node,
    /// Frame payload(`0x01xx`).
    Frame,
    /// Shape payload(`0x03xx`).
    Shape,
    /// Path payload(`0x04xx`).
    Path,
    /// Text payload(`0x05xx`).
    Text,
    /// Image payload(`0x06xx`).
    Image,
    /// modifier(`0x10xx`).
    Modifier,
}

impl PropertyScope {
    /// 정의된 모든 범위(표시 순).
    pub const ALL: [PropertyScope; 7] = [
        PropertyScope::Node,
        PropertyScope::Frame,
        PropertyScope::Shape,
        PropertyScope::Path,
        PropertyScope::Text,
        PropertyScope::Image,
        PropertyScope::Modifier,
    ];

    /// 표기 이름.
    pub fn name(self) -> &'static str {
        match self {
            PropertyScope::Node => "node",
            PropertyScope::Frame => "frame",
            PropertyScope::Shape => "shape",
            PropertyScope::Path => "path",
            PropertyScope::Text => "text",
            PropertyScope::Image => "image",
            PropertyScope::Modifier => "modifier",
        }
    }
}

fn payload_entries(
    scope: PropertyScope,
    table: &'static [PayloadPropertyMetadata],
) -> impl Iterator<Item = RegistryEntry> {
    table.iter().map(move |m| RegistryEntry {
        scope,
        key: m.key,
        name: m.name,
        css: m.css,
        bundle: &[],
    })
}

/// registry 항목 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegistryEntry {
    /// 범위.
    pub scope: PropertyScope,
    /// 고정 numeric key.
    pub key: PropertyKey,
    /// CSS longhand 이름 또는 Stellar 이름.
    pub name: &'static str,
    /// CSS 매핑.
    pub css: CssMapping,
    /// 묶음 key면 나뉜 longhand key.
    pub bundle: &'static [PropertyKey],
}

impl RegistryEntry {
    /// 표시 문자열: 보통 항목은 `name`, 묶음 key는 대응 longhand 이름 목록입니다.
    pub fn display_label(&self) -> String {
        if self.bundle.is_empty() {
            return self.name.to_string();
        }
        self.bundle
            .iter()
            .filter_map(|key| entry(self.scope, *key))
            .map(|e| e.name)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// 모든 registry 항목(범위 순, 범위 안 key 순).
pub fn entries() -> Vec<RegistryEntry> {
    let node = payload_entries(PropertyScope::Node, &NODE_PROPERTIES);
    let frame = FRAME_PROPERTIES.iter().map(|m| RegistryEntry {
        scope: PropertyScope::Frame,
        key: m.key,
        name: m.name,
        css: m.css,
        bundle: m.longhands,
    });
    let modifier = MODIFIER_PROPERTIES.iter().map(|m| RegistryEntry {
        scope: PropertyScope::Modifier,
        key: m.key,
        name: m.name,
        css: m.css,
        bundle: m.longhands,
    });
    node.chain(frame)
        .chain(super::border::registry_entries())
        .chain(payload_entries(PropertyScope::Shape, &SHAPE_PROPERTIES))
        .chain(payload_entries(PropertyScope::Path, &PATH_PROPERTIES))
        .chain(payload_entries(PropertyScope::Text, &TEXT_PROPERTIES))
        .chain(super::typography::registry_entries())
        .chain(payload_entries(PropertyScope::Image, &IMAGE_PROPERTIES))
        .chain(modifier)
        .collect()
}

/// `scope`의 `key` 항목.
pub fn entry(scope: PropertyScope, key: PropertyKey) -> Option<RegistryEntry> {
    entries()
        .into_iter()
        .find(|e| e.scope == scope && e.key == key)
}

/// `scope`에서 이름이 `name`인 편집 항목. 묶음 key는 이름으로 찾지 않습니다. 묶음 key는 이전 command·journal
/// decode 전용이고 새 편집은 longhand key를 씁니다(ADR-0075 결정 1). 묶음 key는 [`entry`]로 key를 주고 찾습니다.
pub fn entry_by_name(scope: PropertyScope, name: &str) -> Option<RegistryEntry> {
    entries()
        .into_iter()
        .find(|e| e.scope == scope && e.name == name && e.bundle.is_empty())
}

/// `scope`에서 이름이 `name`인 편집 key([`entry_by_name`]의 key). 이름은 범위 안에서만 유일합니다(예: `transform`은
/// Frame 0x0102와 Transform modifier 0x1011). 이름으로 key를 찾는 경로는 항상 범위를 줍니다.
pub fn key_of(scope: PropertyScope, name: &str) -> Option<PropertyKey> {
    entry_by_name(scope, name).map(|e| e.key)
}

/// 이름이 `name`인 모든 범위의 편집 항목(범위 순). 둘 이상이면 범위 없이 key를 정할 수 없습니다.
pub fn entries_named(name: &str) -> Vec<RegistryEntry> {
    entries()
        .into_iter()
        .filter(|e| e.name == name && e.bundle.is_empty())
        .collect()
}

/// key의 registry 이름(묶음 key 포함). key는 범위와 무관하게 유일한 대역 규칙을 씁니다. 모르는 key는 `None`.
pub fn name_of(key: PropertyKey) -> Option<&'static str> {
    entries().into_iter().find(|e| e.key == key).map(|e| e.name)
}

/// `scope` 하나의 편집 항목 이름을 담은 이름 registry(III.2.1). 범위마다 registry를 따로 만듭니다. 여러 범위를 한
/// registry에 넣으면 `transform`처럼 범위마다 다른 key를 가진 이름의 역조회가 마지막 등록으로 덮여 모호해집니다.
/// 묶음 key는 이름으로 찾지 않으므로 넣지 않습니다(ADR-0075 결정 1).
pub fn name_registry(scope: PropertyScope) -> PropertyNameRegistry {
    let mut registry = PropertyNameRegistry::new();
    for entry in entries()
        .into_iter()
        .filter(|e| e.scope == scope && e.bundle.is_empty())
    {
        registry.register(entry.key, entry.name);
    }
    registry
}

/// key의 표시 문자열(범위와 무관하게 key가 유일한 대역 규칙을 씁니다). 모르는 key는 `None`.
pub fn display_label(key: PropertyKey) -> Option<String> {
    entries()
        .into_iter()
        .find(|e| e.key == key)
        .map(|e| e.display_label())
}

/// registry 전체의 결정론적 텍스트(golden과 속성 모델 표 비교용). 한 줄에 항목 하나:
/// `scope 0xKEY name | status [flags] | longhands | grammar | rules`.
pub fn snapshot_text() -> String {
    let mut out = String::new();
    for e in entries() {
        let flags = e.css.flags();
        let rules: Vec<String> = e
            .css
            .rules
            .iter()
            .map(|r| format!("{}={}", r.variant, r.status.name()))
            .collect();
        out.push_str(&format!(
            "{} 0x{:04x} {} | {}{} | {} | {} | {}\n",
            e.scope.name(),
            e.key.0,
            e.name,
            e.css.status.name(),
            if flags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", flags.join(", "))
            },
            if e.css.longhands.is_empty() {
                "-".to_string()
            } else {
                e.css.longhands.join(", ")
            },
            e.css.grammar.map_or("-", |g| g.name()),
            if rules.is_empty() {
                "-".to_string()
            } else {
                rules.join(", ")
            },
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_snapshot_matches_golden() {
        // 검증 기준(IX.11.2·IX.11.3): registry snapshot. 갱신은 STELLAR_UPDATE_GOLDEN=1.
        let actual = snapshot_text();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/css/registry_snapshot.txt");
        if std::env::var_os("STELLAR_UPDATE_GOLDEN").is_some() {
            std::fs::write(path, &actual).unwrap();
        }
        let golden = include_str!("registry_snapshot.txt");
        assert_eq!(actual, golden, "registry snapshot이 golden과 다릅니다");
    }
}
