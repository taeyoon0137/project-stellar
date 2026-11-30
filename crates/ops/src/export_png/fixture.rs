//! PNG 내보내기 테스트 fixture(ADR-0116 결정 5). 프로덕션 경로에서 사용하지 않습니다.
//!
//! 문서 1, 페이지 2, View 3(root 10). root Frame 10은 40×20 빨간 배경(world (100, 50)), 자식 Frame 11은 10×10 파란
//! 배경((5, 5))이고 Opacity 0.5 modifier를 가집니다. 변형은 Text 12(headless layout 없음)나 Shadow modifier를
//! 더합니다. 이미지 변형은 Image 13(4×2, (20, 5))이 이미지 asset 20을 그립니다([`save_image_project`]가 PNG 내용과 asset
//! record를 같은 generation에 저장).
#![cfg(any(test, feature = "test-support"))]

use std::path::Path;

use stellar_assets::media_type::MediaType;
use stellar_assets::policy::AssetImportPolicy;
use stellar_assets::record::AssetRecord;
use stellar_assets::store::AssetStore;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::frame::FramePayload;
use stellar_document::image::ImagePayload;
use stellar_document::model::DocumentModel;
use stellar_document::modifier::{ModifierEntry, ModifierId, ModifierPayload, ModifierStack};
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::text::{Paragraph, TextPayload};

use crate::core_types::color::{Color, ColorSpace};
use crate::core_types::ids::StableId;
use crate::core_types::order_key::OrderKey;
use crate::core_types::reference::AssetRef;
use crate::core_types::text::UserText;
use crate::core_types::value::{FiniteF32, Size2, Transform2D, Vec2};

/// 결정론 fixture id.
pub fn id(n: u64) -> StableId {
    StableId::new_v7(n, 0, n)
}

/// 문서 id.
pub fn document_id() -> StableId {
    id(1)
}

/// View id.
pub fn view_id() -> StableId {
    id(3)
}

/// fixture 변형.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// Frame 둘(불투명 빨강, 반투명 파랑).
    Plain,
    /// Text 하나를 더함(headless 변환은 Text를 넣지 못함).
    WithText,
    /// 파란 Frame에 Shadow modifier를 더함(CPU target 미지원 효과).
    WithShadow,
    /// Image 13(4×2, root 기준 (20, 5))이 이미지 asset [`image_asset_id`]를 그림.
    WithImage,
}

/// [`Variant::WithImage`]의 Image가 참조하는 asset id.
pub fn image_asset_id() -> StableId {
    id(20)
}

fn frame(w: f32, h: f32, x: f32, y: f32, rgb: [f32; 3]) -> FramePayload {
    FramePayload {
        size: Size2::new(w, h).unwrap(),
        transform: Transform2D::new(1.0, 0.0, 0.0, 1.0, x, y).unwrap(),
        background: Some(Color::new(ColorSpace::Srgb, rgb[0], rgb[1], rgb[2], 1.0).unwrap()),
        ..FramePayload::default()
    }
}

fn record(n: u64, parent: Option<u64>, key: u8, payload: NodePayload) -> NodeRecord {
    NodeRecord {
        id: id(n),
        parent: parent.map(id),
        order_key: OrderKey::from_bytes(vec![key]).unwrap(),
        visible: true,
        locked: false,
        display_name: format!("n{n}"),
        payload,
    }
}

fn entry(n: u64, key: u8, payload: ModifierPayload) -> ModifierEntry {
    ModifierEntry {
        id: ModifierId::new(id(n)),
        order: OrderKey::from_bytes(vec![key]).unwrap(),
        kind: payload.kind(),
        enabled: true,
        payload,
    }
}

/// fixture 문서.
pub fn document(variant: Variant) -> DocumentModel {
    let mut definition = DocumentDefinition::new(document_id(), "PNG fixture".into());
    let mut page = PageDefinition::new(id(2), "페이지".into());
    page.add_view(ViewDefinition::new(view_id(), "화면".into(), id(10)))
        .unwrap();
    definition.add_page(page).unwrap();
    let mut model = DocumentModel::new(definition);
    model
        .insert_node(record(
            10,
            None,
            0x10,
            NodePayload::Frame(frame(40.0, 20.0, 100.0, 50.0, [1.0, 0.0, 0.0])),
        ))
        .unwrap();
    model
        .insert_node(record(
            11,
            Some(10),
            0x10,
            NodePayload::Frame(frame(10.0, 10.0, 5.0, 5.0, [0.0, 0.0, 1.0])),
        ))
        .unwrap();
    let mut stack = ModifierStack::new(id(11));
    stack
        .insert(entry(
            111,
            0x10,
            ModifierPayload::Opacity {
                value: FiniteF32::new(0.5).unwrap(),
            },
        ))
        .unwrap();
    if variant == Variant::WithShadow {
        stack
            .insert(entry(
                112,
                0x20,
                ModifierPayload::Shadow {
                    color: Color::new(ColorSpace::Srgb, 0.0, 0.0, 0.0, 0.5).unwrap(),
                    offset: Vec2::new(1.0, 1.0).unwrap(),
                    blur: FiniteF32::new(2.0).unwrap(),
                },
            ))
            .unwrap();
    }
    model.set_modifier_stack(stack).unwrap();
    if variant == Variant::WithImage {
        model
            .insert_node(record(
                13,
                Some(10),
                0x30,
                NodePayload::Image(ImagePayload::new(
                    AssetRef::new(image_asset_id()),
                    Size2::new(4.0, 2.0).unwrap(),
                )),
            ))
            .unwrap();
        let mut stack = ModifierStack::new(id(13));
        stack
            .insert(entry(
                131,
                0x10,
                ModifierPayload::Transform(
                    Transform2D::new(1.0, 0.0, 0.0, 1.0, 20.0, 5.0).unwrap(),
                ),
            ))
            .unwrap();
        model.set_modifier_stack(stack).unwrap();
    }
    if variant == Variant::WithText {
        model
            .insert_node(record(
                12,
                Some(10),
                0x20,
                NodePayload::Text(
                    TextPayload::new(
                        UserText::new("PNG"),
                        vec![Paragraph { style: 0 }],
                        Vec::new(),
                    )
                    .unwrap(),
                ),
            ))
            .unwrap();
    }
    model
}

/// `width`×`height` 단색 RGBA PNG(8-bit, 압축은 export zlib).
pub fn solid_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    use stellar_export::png::zlib::{compress, crc32};
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc32(&typed).to_be_bytes());
    }
    // 줄마다 filter byte 0(None) 뒤에 pixel이 옵니다.
    let mut row = vec![0u8];
    row.extend(rgba.iter().copied().cycle().take(width as usize * 4));
    let raw = row.repeat(height as usize);
    let mut out = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &compress(&raw, &mut || true).unwrap());
    chunk(&mut out, b"IEND", &[]);
    out
}

/// scaffold한 `root`에 `png` 내용을 이미지 asset으로 가져오고, [`Variant::WithImage`] 문서와 그 asset record를 한
/// generation으로 저장합니다(제품 저장 파이프라인). 저장한 asset record를 돌려줍니다.
pub fn save_image_project(root: &Path, png: &[u8]) -> AssetRecord {
    use stellar_project::document_io::serialize::serialize_document;
    use stellar_storage::chunk::id::ChunkId;
    use stellar_storage::chunk::kinds::KIND_ASSET_METADATA;
    use stellar_storage::chunk::planner::LogicalChunkState;
    use stellar_storage::generation::loader::load_current_generation;
    use stellar_storage::save::cancel::{run_save, CancelToken};
    use stellar_storage::save::commit::SavedGenerationState;
    use stellar_storage::save::plan::build_save_plan;

    let source = root.join("source-image.png");
    std::fs::write(&source, png).expect("원본 PNG");
    let policy =
        AssetImportPolicy::from_config_str(include_str!("../../../../config/asset-import.yaml"))
            .expect("출하된 import 정책");
    let request = policy
        .request(&source, &MediaType::new("image/png").expect("media type"))
        .expect("PNG import 요청")
        .without_source_metadata();
    let record = AssetStore::new(root)
        .import_file(&request)
        .expect("PNG import")
        .record;
    std::fs::remove_file(&source).expect("원본 정리");

    let project = crate::test_support::project_id();
    let base = load_current_generation(root, project).ok();
    let serialized = serialize_document(&document(Variant::WithImage)).expect("serialize");
    let mut states = serialized.to_dirty_states();
    states.push(LogicalChunkState::Dirty {
        chunk_id: ChunkId::from_stable_id(image_asset_id()),
        kind: KIND_ASSET_METADATA,
        schema_version: 1,
        payload: record.encode().expect("asset record"),
    });
    let plan = build_save_plan(
        base.as_ref(),
        project,
        1,
        &states,
        vec![serialized.document_id],
    )
    .expect("plan");
    let mut memory = SavedGenerationState::new(
        base.as_ref()
            .map(|b| (b.manifest.generation, b.manifest_hash)),
    );
    run_save(root, &plan, &mut memory, &CancelToken::new()).expect("save");
    record
}
