//! 창이 증분 저장 기준으로 쥐는 문서 레코드 사본의 메모리 실측(ADR-0150 Consequences). 기본 시험에서는 빼고
//! (`#[ignore]`) release로 실행합니다.
//!
//! ```text
//! cargo test -p stellar-runtime --release --test saved_source_memory -- --ignored --nocapture
//! ```
//!
//! 창 session은 열기·저장·외부 변경 반영 때의 문서 레코드(`DocumentModel::to_records`)를 증분 인코딩 기준으로
//! 쥡니다. 이 시험 binary의 할당자는 살아 있는 heap bytes를 세므로, 레코드 사본 하나를 만들기 전후 차이가 그 기준이
//! 더하는 메모리입니다. 비교를 위해 같은 문서 모델을 만드는 데 남은 bytes도 적습니다.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::records::{NodePayload, NodeRecord};

/// 살아 있는 heap bytes를 세는 할당자.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: 모든 연산을 System 할당자에 그대로 위임하고, 부가 작업(크기 더하기·빼기)은 할당하지 않습니다.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: System 할당자에 같은 layout을 넘깁니다.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: 이 할당자가 System으로 받은 pointer와 같은 layout입니다.
        unsafe { System.dealloc(pointer, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn sid(n: u64) -> StableId {
    StableId::new_v7(1_700_000_000_000 + n, 0x0123, n)
}

/// View 하나: root 아래 `groups`개 Frame, 각 아래 `per`개 Frame(`window_session::source_bench`의 큰 문서와 같은 모양).
fn large_document(groups: u64, per: u64) -> DocumentModel {
    let mut definition = DocumentDefinition::new(sid(1), "큰 문서".into());
    let mut page = PageDefinition::new(sid(2), "페이지".into());
    page.add_view(ViewDefinition::new(sid(3), "화면".into(), sid(10)))
        .unwrap();
    definition.add_page(page).unwrap();
    let mut model = DocumentModel::new(definition);
    let frame = |id: u64, parent: Option<u64>, index: u64| NodeRecord {
        id: sid(id),
        parent: parent.map(sid),
        order_key: OrderKey::from_bytes(vec![
            0x10 + (index / 200) as u8,
            0x10 + (index % 200) as u8,
        ])
        .unwrap(),
        visible: true,
        locked: false,
        display_name: format!("n{id}"),
        payload: NodePayload::Frame(FramePayload::default()),
    };
    model.insert_node(frame(10, None, 0)).unwrap();
    for g in 0..groups {
        let group = 1_000 + g;
        model.insert_node(frame(group, Some(10), g)).unwrap();
        for c in 0..per {
            model
                .insert_node(frame(100_000 + g * 1_000 + c, Some(group), c))
                .unwrap();
        }
    }
    model
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

#[test]
#[ignore = "실측(release로 실행)"]
fn measure_saved_source_records_memory() {
    for (groups, per) in [(100, 100), (200, 250), (400, 500)] {
        let start = LIVE.load(Ordering::Relaxed);
        let model = large_document(groups, per);
        let after_model = LIVE.load(Ordering::Relaxed);
        let records = std::sync::Arc::new(model.to_records().unwrap());
        let after_records = LIVE.load(Ordering::Relaxed);
        println!(
            "nodes={} model={:.1}MiB saved_records={:.1}MiB ({:.0} bytes/node)",
            model.node_count(),
            mib(after_model - start),
            mib(after_records - after_model),
            (after_records - after_model) as f64 / model.node_count() as f64,
        );
        drop(records);
        drop(model);
    }
}
