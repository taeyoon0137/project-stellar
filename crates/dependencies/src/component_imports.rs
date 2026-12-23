//! 사용 프로젝트가 저장한 외부 component 참조 표 (ADR-0137 결정 1).
//!
//! `stellar.yaml` 의존성 선언의 `components` 목록([`DependencyDeclaration::components`])을 component StableId →
//! [`ExternalComponentRef`] 표로 바꿉니다. 문서 instance payload는 component StableId만 담으므로 instance가 어느 의존성의
//! component를 가리키는지는 이 표가 정합니다. 같은 StableId를 두 선언이 저장했으면 둘 다 남기고, 판정하는 쪽이 모호로
//! 다룹니다(선언 이름 순).

use std::collections::BTreeMap;

use stellar_core_types::reference::ComponentRef;

use crate::declaration::DependencyDeclaration;
use crate::external_ref::ExternalComponentRef;

/// component StableId → 저장된 외부 참조.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentImports {
    by_component: BTreeMap<ComponentRef, Vec<ExternalComponentRef>>,
}

impl ComponentImports {
    /// 사용 프로젝트 root 선언에서 만듭니다.
    pub fn from_declarations(declarations: &[DependencyDeclaration]) -> ComponentImports {
        let mut by_component: BTreeMap<ComponentRef, Vec<ExternalComponentRef>> = BTreeMap::new();
        for declaration in declarations {
            for component in &declaration.components {
                by_component
                    .entry(*component)
                    .or_default()
                    .push(ExternalComponentRef::new(
                        declaration.name.clone(),
                        declaration.library_id,
                        *component,
                    ));
            }
        }
        for refs in by_component.values_mut() {
            refs.sort_by(|a, b| a.dependency().cmp(b.dependency()));
            refs.dedup();
        }
        ComponentImports { by_component }
    }

    /// `component`를 저장한 참조(선언 이름 순). 없으면 빈 slice입니다.
    pub fn get(&self, component: ComponentRef) -> &[ExternalComponentRef] {
        self.by_component
            .get(&component)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// 저장된 참조가 하나도 없는지.
    pub fn is_empty(&self) -> bool {
        self.by_component.is_empty()
    }

    /// 모든 (component, 참조) 쌍(component 순).
    pub fn iter(&self) -> impl Iterator<Item = (ComponentRef, &[ExternalComponentRef])> {
        self.by_component
            .iter()
            .map(|(c, refs)| (*c, refs.as_slice()))
    }
}
