//! SVG writer 테스트 (XX.3.3).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use stellar_core_types::color::Color;
use stellar_core_types::reference::AssetRef;
use stellar_core_types::revision::{DocumentRevision, SceneRevision};
use stellar_core_types::value::Transform2D;
use stellar_scene::handle::SnapshotHandle;
use stellar_scene::node::{CornerRadii, HitTestMeta, RectPrimitive, SceneNodeSpec, ZOrder};
use stellar_scene::stack::{
    ClipStackRef, Opacity, Paint, PaintStack, PaintStackRef, StrokeCap, StrokeLayer,
};
use stellar_scene::SceneSnapshot;

use super::*;
use crate::capture::{
    AssetRevision, EncodedImage, ExportAssetSource, FontRevision, ImageMedia, ResourcePins,
    SceneSource,
};
use crate::preflight::ConfirmedExport;
use crate::request::ExportRequest;
use crate::test_fixtures::{self as fx, Basic};
use crate::text::NoText;

mod vector;

const GOLDEN: &str = include_str!("../../../tests/fixtures/basic_view_v1.svg");

const PINS: ResourcePins = ResourcePins {
    fonts: FontRevision(1),
    assets: AssetRevision(3),
};

/// 고정 revision별 asset 내용.
#[derive(Default)]
struct Assets(HashMap<(AssetRef, AssetRevision), EncodedImage>);

impl ExportAssetSource for Assets {
    fn encoded_image(&self, asset: AssetRef, revision: AssetRevision) -> Option<EncodedImage> {
        self.0.get(&(asset, revision)).cloned()
    }
}

fn assets() -> Assets {
    let mut map = HashMap::new();
    map.insert(
        (fx::asset(1), AssetRevision(3)),
        EncodedImage::new(ImageMedia::Png, Arc::from(b"stellar-png".to_vec()), 60, 40).unwrap(),
    );
    map.insert(
        (fx::asset(2), AssetRevision(3)),
        EncodedImage::new(ImageMedia::Jpeg, Arc::from(b"other".to_vec()), 10, 10).unwrap(),
    );
    Assets(map)
}

fn capture(snapshot: SceneSnapshot, request: ExportRequest) -> ExportCapture {
    ExportCapture::new(
        request,
        SceneSource {
            view: fx::view_id(),
            target_profile: fx::profile(),
            snapshot: SnapshotHandle::new(snapshot),
        },
        PINS,
    )
    .unwrap()
}

/// writer 동작만 보는 테스트용 진행 허가(진단은 preflight 테스트가 검사합니다).
fn confirmed(capture: &ExportCapture) -> ConfirmedExport {
    ConfirmedExport::assume_confirmed(capture.clone())
}

fn svg_request() -> ExportRequest {
    fx::view_request(ExportFormat::Svg)
}

fn write(capture: &ExportCapture) -> Result<SvgDocument, SvgExportError> {
    write_svg(
        &confirmed(capture),
        &assets(),
        &NoText,
        &SvgWriteOptions::default(),
    )
}

fn write_snapshot(snapshot: SceneSnapshot) -> Result<SvgDocument, SvgExportError> {
    write(&capture(snapshot, svg_request()))
}

/// 출력 구조 검사: 태그 균형, id 유일, 모든 `url(#…)`이 정의된 id를 가리킴, `<text` 없음.
///
/// writer 출력에는 text node·주석·CDATA가 없고 속성 값에 `<`·`>`가 없으므로 태그 단위로 충분합니다.
fn validate(svg: &str) -> BTreeSet<String> {
    assert!(svg.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg "));
    assert!(svg.ends_with("</svg>\n"));
    assert!(!svg.contains("<text"), "text 요소 없음");
    let mut open: Vec<&str> = Vec::new();
    let mut ids = BTreeSet::new();
    let mut rest = svg;
    while let Some(start) = rest.find('<') {
        let between = &rest[..start];
        assert!(between.trim().is_empty(), "태그 밖 내용 없음: {between:?}");
        let end = rest[start..].find('>').expect("닫는 >") + start;
        let tag = &rest[start + 1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name), "닫는 태그 순서");
            continue;
        }
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap();
        for part in tag.split(" id=\"").skip(1) {
            let id = &part[..part.find('"').unwrap()];
            assert!(ids.insert(id.to_string()), "id 중복: {id}");
        }
        if !tag.ends_with('/') {
            open.push(name);
        }
    }
    assert!(open.is_empty(), "닫히지 않은 태그: {open:?}");
    for part in svg.split("url(#").skip(1) {
        let id = &part[..part.find(')').unwrap()];
        assert!(ids.contains(id), "정의되지 않은 참조: {id}");
    }
    ids
}

#[test]
fn basic_view_matches_golden() {
    let document = write_snapshot(fx::basic_snapshot(&Basic::default())).unwrap();
    if std::env::var_os("STELLAR_EXPORT_UPDATE_GOLDEN").is_some() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/basic_view_v1.svg"
        );
        std::fs::write(path, document.as_str()).unwrap();
        return;
    }
    assert_eq!(document.as_str(), GOLDEN);
    let ids = validate(document.as_str());
    // Frame·Shape·Path·Image 그룹 + frame bounds clip 1개(자식 공유) + 테두리 자기 기하 clip 1개.
    assert_eq!(document.groups(), 4);
    assert_eq!(document.clip_definitions(), 2);
    assert_eq!(ids.len(), 6);
    assert!(ids.contains(&format!("n-{}", fx::node_id(1))));
    assert!(ids.contains(&format!("n-{}-g", fx::node_id(1))));
    assert!(ids.contains(&format!("n-{}-c1", fx::node_id(2))));
}

fn snapshot_of(nodes: Vec<SceneNode>) -> SceneSnapshot {
    SceneSnapshot::new(
        DocumentRevision(1),
        SceneRevision(1),
        nodes.into_iter().map(Arc::new).collect(),
    )
    .unwrap()
}
