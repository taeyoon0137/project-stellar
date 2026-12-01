//! 제한 YAML 지원 (IV.1).
//!
//! - [`value`]: 값 트리 타입 [`YamlValue`](IV.1.1).
//! - [`loader`]: 텍스트 → 값 트리 제한 loader(IV.1.2).
//! - [`scalar`]: 스칼라의 엄격한 타입 해석(IV.1.4).
//! - [`writer`]: 값 트리 → canonical 텍스트(IV.1.5).

pub mod loader;
pub mod scalar;
pub mod value;
pub mod writer;

pub use loader::{
    load_restricted, load_restricted_located, LoaderError, LoaderErrorKind, Located, Position,
};
pub use value::YamlValue;
pub use writer::{write_canonical, write_canonical_checked, WriteError};
