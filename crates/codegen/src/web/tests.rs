//! XXII.2.4 검증: HTML/ARIA golden, 정적 접근성 검사 fixture(통과·위반 규칙별).

use stellar_accessibility::node::StateKind;

use crate::fixture::{self as fx, sid, Fixture};
use crate::web::aria::{map_accessibility, Facet, WebNote, WebNoteKind};
use crate::web::check::{check_against_ir, check_document};

#[test]
fn site_profile_maps_to_golden_html_and_passes_static_check() {
    // 검증 기준(XXII.2.4): 정적 접근성 검사 fixture. fixture View의 접근성 tree를 HTML/ARIA로 매핑한 결과가
    // golden과 같고 정적 검사 issue가 없습니다.
    let fixture = Fixture::new();
    let ir = fixture.ir(&fx::web_profile());
    let web = map_accessibility(&ir);
    fx::check_golden("web_aria_site.html", &web.to_html());
    assert_eq!(check_document(&web.document), Vec::new());
    assert_eq!(check_against_ir(&ir, &web.document), Vec::new());
    // 상태 변수에 묶인 값은 초기값을 쓰고, 정적 HTML이 표현하지 못하는 modal은 노트로 남깁니다.
    assert_eq!(
        web.notes,
        vec![
            WebNote {
                node: sid(8),
                kind: WebNoteKind::DynamicBinding(Facet::State(StateKind::Checked)),
            },
            WebNote {
                node: sid(10),
                kind: WebNoteKind::DynamicBinding(Facet::State(StateKind::Checked)),
            },
            WebNote {
                node: sid(11),
                kind: WebNoteKind::DynamicBinding(Facet::Value),
            },
            WebNote {
                node: sid(12),
                kind: WebNoteKind::DynamicBinding(Facet::State(StateKind::Disabled)),
            },
            WebNote {
                node: sid(16),
                kind: WebNoteKind::NoEquivalent(Facet::State(StateKind::Modal)),
            },
        ]
    );
}
