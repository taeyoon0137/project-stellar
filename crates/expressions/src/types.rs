//! 표현식 타입 (VIII.1.1).
//!
//! - [`ExpressionType`]: [`TypedValue`]의 variant와 1:1로 대응하는 **비-nullable** 값 타입입니다.
//!   [`ExpressionType::of`]는 `TypedValue`의 모든 variant를 wildcard 없이 매핑하므로, 값 variant가
//!   추가되면 이 매핑을 갱신하기 전까지 컴파일되지 않습니다.
//! - [`Optional<T>`]: nullable 타입입니다. 일반 타입에 "null 허용" 플래그를 섞지 않고 별도 타입으로만
//!   표현합니다. 내부 타입 `T`는 봉인된 [`NonNullType`]만 허용하므로 `Optional<Optional<T>>` 중첩은
//!   컴파일되지 않습니다.
//! - [`TypeSpec`]: 표현식 위치(노드 결과·인자·property)의 전체 타입으로, 값이 반드시 있어야 하는
//!   `Required`와 값 없음을 허용하는 `Optional`을 구분합니다.
//!
//! 이 모듈은 새 numeric registry 번호를 만들지 않습니다. 타입과 값의 대응은 `TypedValue`의 안정
//! type tag(III.3.5)를 그대로 따릅니다.

use std::fmt;

use stellar_core_types::typed_value::TypedValue;

/// enum 타입 식별자. [`stellar_core_types::typed_value::EnumValue::enum_type`]과 같은 numeric ID입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnumTypeId(u32);

impl EnumTypeId {
    /// numeric enum 타입 ID로부터 만듭니다.
    pub const fn new(raw: u32) -> EnumTypeId {
        EnumTypeId(raw)
    }

    /// numeric enum 타입 ID.
    pub const fn raw(&self) -> u32 {
        self.0
    }
}

/// 비-nullable 표현식 값 타입 (VIII.1.1).
///
/// variant는 [`TypedValue`]의 variant와 같은 순서·같은 개수(13개)로 1:1 대응합니다. `Enum`은 서로
/// 다른 enum 타입을 구분하기 위해 [`EnumTypeId`]를 가집니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExpressionType {
    /// 불리언(`TypedValue::Boolean`).
    Boolean,
    /// 무차원 수치(`TypedValue::Number`).
    Number,
    /// 문자열(`TypedValue::String`).
    String,
    /// 특정 enum 타입의 값(`TypedValue::Enum`).
    Enum(EnumTypeId),
    /// 길이(`TypedValue::Length`).
    Length,
    /// 백분율(`TypedValue::Percentage`).
    Percentage,
    /// 각도(`TypedValue::Angle`).
    Angle,
    /// 지속 시간(`TypedValue::Duration`).
    Duration,
    /// 색상(`TypedValue::Color`).
    Color,
    /// 그라디언트(`TypedValue::Gradient`).
    Gradient,
    /// 그림자(`TypedValue::Shadow`).
    Shadow,
    /// 타이포그래피(`TypedValue::Typography`).
    Typography,
    /// 리소스 참조(`TypedValue::ResourceRef`).
    ResourceRef,
}

impl ExpressionType {
    /// variant 수. `TypedValue` variant 수(13)와 같아야 합니다.
    pub const VARIANT_COUNT: usize = 13;

    /// 값의 표현식 타입. `TypedValue`의 모든 variant를 wildcard 없이 매핑합니다.
    pub fn of(value: &TypedValue) -> ExpressionType {
        match value {
            TypedValue::Boolean(_) => ExpressionType::Boolean,
            TypedValue::Number(_) => ExpressionType::Number,
            TypedValue::String(_) => ExpressionType::String,
            TypedValue::Enum(e) => ExpressionType::Enum(EnumTypeId::new(e.enum_type())),
            TypedValue::Length(_) => ExpressionType::Length,
            TypedValue::Percentage(_) => ExpressionType::Percentage,
            TypedValue::Angle(_) => ExpressionType::Angle,
            TypedValue::Duration(_) => ExpressionType::Duration,
            TypedValue::Color(_) => ExpressionType::Color,
            TypedValue::Gradient(_) => ExpressionType::Gradient,
            TypedValue::Shadow(_) => ExpressionType::Shadow,
            TypedValue::Typography(_) => ExpressionType::Typography,
            TypedValue::ResourceRef(_) => ExpressionType::ResourceRef,
        }
    }

    /// 값이 이 타입인지 여부. `Enum`은 enum 타입 ID까지 같아야 합니다.
    pub fn matches(&self, value: &TypedValue) -> bool {
        ExpressionType::of(value) == *self
    }

    /// 진단용 타입 이름(`Enum`은 ID 없이 `Enum`).
    pub const fn name(&self) -> &'static str {
        match self {
            ExpressionType::Boolean => "Boolean",
            ExpressionType::Number => "Number",
            ExpressionType::String => "String",
            ExpressionType::Enum(_) => "Enum",
            ExpressionType::Length => "Length",
            ExpressionType::Percentage => "Percentage",
            ExpressionType::Angle => "Angle",
            ExpressionType::Duration => "Duration",
            ExpressionType::Color => "Color",
            ExpressionType::Gradient => "Gradient",
            ExpressionType::Shadow => "Shadow",
            ExpressionType::Typography => "Typography",
            ExpressionType::ResourceRef => "ResourceRef",
        }
    }
}

impl ExpressionType {
    /// 텍스트 원본·식 문장의 타입 이름(ADR-0161): `boolean`, `number`, `string`, `enum(<번호>)`, `length`,
    /// `percentage`, `angle`, `duration`, `color`, `gradient`, `shadow`, `typography`, `resource-ref`.
    pub fn source_name(&self) -> String {
        let name = match self {
            ExpressionType::Enum(id) => return format!("enum({})", id.raw()),
            ExpressionType::Boolean => "boolean",
            ExpressionType::Number => "number",
            ExpressionType::String => "string",
            ExpressionType::Length => "length",
            ExpressionType::Percentage => "percentage",
            ExpressionType::Angle => "angle",
            ExpressionType::Duration => "duration",
            ExpressionType::Color => "color",
            ExpressionType::Gradient => "gradient",
            ExpressionType::Shadow => "shadow",
            ExpressionType::Typography => "typography",
            ExpressionType::ResourceRef => "resource-ref",
        };
        name.to_owned()
    }

    /// [`ExpressionType::source_name`]의 역. enum 번호는 앞자리 0 없는 10진 `u32`만 받습니다.
    pub fn from_source_name(name: &str) -> Option<ExpressionType> {
        Some(match name {
            "boolean" => ExpressionType::Boolean,
            "number" => ExpressionType::Number,
            "string" => ExpressionType::String,
            "length" => ExpressionType::Length,
            "percentage" => ExpressionType::Percentage,
            "angle" => ExpressionType::Angle,
            "duration" => ExpressionType::Duration,
            "color" => ExpressionType::Color,
            "gradient" => ExpressionType::Gradient,
            "shadow" => ExpressionType::Shadow,
            "typography" => ExpressionType::Typography,
            "resource-ref" => ExpressionType::ResourceRef,
            other => {
                let raw = other.strip_prefix("enum(")?.strip_suffix(')')?;
                ExpressionType::Enum(EnumTypeId::new(parse_canonical_u32(raw)?))
            }
        })
    }
}

/// 앞자리 0 없는 10진 `u32`(`0`은 그대로).
pub(crate) fn parse_canonical_u32(text: &str) -> Option<u32> {
    if text.is_empty()
        || !text.bytes().all(|b| b.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

impl fmt::Display for ExpressionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExpressionType::Enum(id) => write!(f, "Enum({})", id.raw()),
            other => f.write_str(other.name()),
        }
    }
}

/// [`NonNullType`] 봉인. 외부 crate는 구현할 수 없습니다.
mod sealed {
    /// 봉인 marker.
    pub trait Sealed {}

    impl Sealed for super::ExpressionType {}
}

/// 비-nullable 타입 marker. [`ExpressionType`]만 구현하며 봉인되어 있습니다.
///
/// [`Optional`]은 `NonNullType`이 아니므로 `Optional<Optional<T>>`는 만들 수 없습니다.
///
/// ```compile_fail
/// use stellar_expressions::types::{ExpressionType, Optional};
/// let _nested: Optional<Optional<ExpressionType>> =
///     Optional::new(Optional::new(ExpressionType::Length));
/// ```
///
/// 외부 crate는 봉인된 trait을 구현할 수 없습니다.
///
/// ```compile_fail
/// use stellar_expressions::types::NonNullType;
/// #[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// struct Custom;
/// impl NonNullType for Custom {}
/// ```
pub trait NonNullType: sealed::Sealed + Copy + Eq + fmt::Debug {}

impl NonNullType for ExpressionType {}

/// nullable 타입 `Optional<T>` (VIII.1.1). 값이 없거나 `T` 타입 값입니다.
///
/// ```
/// use stellar_expressions::types::{ExpressionType, Optional};
/// let maybe_length = Optional::new(ExpressionType::Length);
/// assert_eq!(maybe_length.inner(), ExpressionType::Length);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Optional<T: NonNullType>(T);

impl<T: NonNullType> Optional<T> {
    /// 비-nullable 타입을 nullable로 감쌉니다.
    pub const fn new(inner: T) -> Optional<T> {
        Optional(inner)
    }

    /// 감싼 비-nullable 타입.
    pub const fn inner(&self) -> T {
        self.0
    }
}

/// 표현식 위치의 전체 타입 (VIII.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TypeSpec {
    /// 값이 반드시 있어야 합니다.
    Required(ExpressionType),
    /// 값이 없을 수 있습니다.
    Optional(Optional<ExpressionType>),
}

impl TypeSpec {
    /// 값 필수 타입.
    pub const fn required(value_type: ExpressionType) -> TypeSpec {
        TypeSpec::Required(value_type)
    }

    /// nullable 타입.
    pub const fn optional(value_type: ExpressionType) -> TypeSpec {
        TypeSpec::Optional(Optional::new(value_type))
    }

    /// 값이 있을 때의 비-nullable 타입.
    pub const fn value_type(&self) -> ExpressionType {
        match self {
            TypeSpec::Required(value_type) => *value_type,
            TypeSpec::Optional(optional) => optional.inner(),
        }
    }

    /// nullable이면 `true`.
    pub const fn is_optional(&self) -> bool {
        matches!(self, TypeSpec::Optional(_))
    }

    /// nullable로 바꿉니다. 이미 nullable이면 그대로입니다(중첩하지 않음).
    pub const fn to_optional(self) -> TypeSpec {
        TypeSpec::optional(self.value_type())
    }

    /// 텍스트 원본의 타입 이름: 비-nullable 이름([`ExpressionType::source_name`]), nullable이면 끝에 `?`.
    pub fn source_name(&self) -> String {
        let base = self.value_type().source_name();
        if self.is_optional() {
            format!("{base}?")
        } else {
            base
        }
    }

    /// [`TypeSpec::source_name`]의 역.
    pub fn from_source_name(name: &str) -> Option<TypeSpec> {
        match name.strip_suffix('?') {
            Some(base) => ExpressionType::from_source_name(base).map(TypeSpec::optional),
            None => ExpressionType::from_source_name(name).map(TypeSpec::required),
        }
    }

    /// 값(없음은 `None`)을 이 타입 위치에 둘 수 있는지 여부.
    pub fn accepts(&self, value: Option<&TypedValue>) -> bool {
        match value {
            Some(value) => self.value_type().matches(value),
            None => self.is_optional(),
        }
    }
}

impl From<ExpressionType> for TypeSpec {
    fn from(value_type: ExpressionType) -> TypeSpec {
        TypeSpec::Required(value_type)
    }
}

impl From<Optional<ExpressionType>> for TypeSpec {
    fn from(optional: Optional<ExpressionType>) -> TypeSpec {
        TypeSpec::Optional(optional)
    }
}

impl fmt::Display for TypeSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TypeSpec::Required(value_type) => write!(f, "{value_type}"),
            TypeSpec::Optional(optional) => write!(f, "Optional<{}>", optional.inner()),
        }
    }
}
