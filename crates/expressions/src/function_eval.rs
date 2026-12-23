//! color·string·수치 함수 evaluator (VIII.4.4).
//!
//! [`apply_function`]은 함수 registry(VIII.1.4)의 각 함수에 대한 값 의미입니다. bytecode evaluator와 AST 기준
//! evaluator가 함께 씁니다. 인자 타입은 type 검사(VIII.2.4)로 보장되고, 값 수준 제약 위반은 typed 오류입니다.
//!
//! **수치**(`min`·`max`·`clamp`·`abs`·`round`·`floor`·`ceil`·`lerp`·`remap`): 단위 타입을 유지하며 f32 기본
//! 연산과 정확 연산(abs·round·floor·ceil — 결과가 구현과 무관하게 정해지는 연산)만 씁니다.
//!
//! - `clamp(v, lo, hi)`: `lo > hi`면 `InvalidArgument(InvertedRange)`.
//! - `round`: 0.5는 0에서 먼 쪽으로.
//! - `lerp(a, b, t) = a + (b − a) × t` (t 범위 제한 없음, 외삽 허용).
//! - `remap(v, i0, i1, o0, o1) = ((v − i0) ÷ (i1 − i0)) × (o1 − o0) + o0`. `i0 == i1`이면 `DivisionByZero`.
//!
//! **색상**(`mix`·`with_alpha`·`to_srgb`·`to_display_p3`): 아키텍처 §10.3대로 선형 색공간에서 계산합니다.
//!
//! - `mix(from, to, t)`: t는 [0, 1]. `to`를 `from`의 색공간으로 변환한 뒤 선형광·premultiplied alpha로 보간하고
//!   다시 인코딩합니다. 결과 색공간은 `from`. t = 0이면 `from`, t = 1이면 변환한 `to`를 그대로 돌려줍니다.
//! - `with_alpha(color, alpha)`: alpha는 [0, 1]. 비연관 RGB는 그대로 둡니다.
//! - `to_srgb`/`to_display_p3`: 같은 색공간이면 그대로, 다르면 transfer decode(III.4.2) → D65 primaries 선형 변환
//!   행렬 → encode. alpha는 유지하고 gamut 밖 값(음수·1 초과)도 자르지 않습니다.
//!
//! **문자열**(`concat`·`replace`·`format_number`): 결과는 [`MAX_STRING_BYTES`] 이하여야 합니다.
//!
//! - `replace(text, search, replacement)`: 겹치지 않는 모든 일치를 왼쪽부터 치환. 빈 `search`는 `EmptySearch`.
//! - `format_number(value, digits)`: digits는 0~9 정수. 고정 소수점 10진 표기(정확한 2진 값의 10진 반올림),
//!   `-0`으로 표기될 결과는 부호를 붙이지 않습니다.

use stellar_core_types::color::{Color, ColorError, ColorSpace};
use stellar_core_types::typed_value::TypedValue;

use crate::eval::{make_numeric, numeric, ArgumentIssue, EvalErrorKind, MAX_STRING_BYTES};
use crate::functions::FunctionId;

/// 선형 Display P3 → 선형 sRGB (D65). 행 우선.
///
/// renderer-core `output_color`도 같은 값을 따로 보관합니다(crate 의존 정책상 공유 불가). 두 사본은
/// `tests/integration/tests/constant_copies.rs`가 대조합니다.
pub(crate) const P3_TO_SRGB: [[f32; 3]; 3] = [
    [1.224_940_1, -0.224_940_4, 0.0],
    [-0.042_056_9, 1.042_057_1, 0.0],
    [-0.019_637_6, -0.078_636_1, 1.098_273_5],
];

/// 선형 sRGB → 선형 Display P3 (D65). 행 우선. 대조는 [`P3_TO_SRGB`]와 같습니다.
pub(crate) const SRGB_TO_P3: [[f32; 3]; 3] = [
    [0.822_462_1, 0.177_538, 0.0],
    [0.033_194_1, 0.966_805_8, 0.0],
    [0.017_082_7, 0.072_397_4, 0.910_519_9],
];

/// 함수 하나를 평가합니다(VIII.4.4). `args`는 signature 순서이며 type 검사를 통과한 값입니다.
pub fn apply_function(
    function: FunctionId,
    args: &[Option<TypedValue>],
) -> Result<Option<TypedValue>, EvalErrorKind> {
    if args.len() != function.signature().arity() {
        return Err(EvalErrorKind::MalformedProgram);
    }
    let invalid = |argument: u16, issue| EvalErrorKind::InvalidArgument {
        function,
        argument,
        issue,
    };
    match function {
        FunctionId::Min | FunctionId::Max => {
            let (value_type, a) = numeric(&args[0])?;
            let (_, b) = numeric(&args[1])?;
            let pick_a = if function == FunctionId::Min {
                a <= b
            } else {
                a >= b
            };
            make_numeric(value_type, if pick_a { a } else { b })
        }
        FunctionId::Clamp => {
            let (value_type, v) = numeric(&args[0])?;
            let (_, lo) = numeric(&args[1])?;
            let (_, hi) = numeric(&args[2])?;
            if lo > hi {
                return Err(invalid(1, ArgumentIssue::InvertedRange));
            }
            let clamped = if v < lo {
                lo
            } else if v > hi {
                hi
            } else {
                v
            };
            make_numeric(value_type, clamped)
        }
        FunctionId::Abs | FunctionId::Round | FunctionId::Floor | FunctionId::Ceil => {
            let (value_type, v) = numeric(&args[0])?;
            let result = match function {
                FunctionId::Abs => v.abs(),
                FunctionId::Round => v.round(),
                FunctionId::Floor => v.floor(),
                _ => v.ceil(),
            };
            make_numeric(value_type, result)
        }
        FunctionId::Lerp => {
            let (value_type, a) = numeric(&args[0])?;
            let (_, b) = numeric(&args[1])?;
            let (_, t) = numeric(&args[2])?;
            make_numeric(value_type, a + (b - a) * t)
        }
        FunctionId::Remap => {
            let (_, v) = numeric(&args[0])?;
            let (_, in_min) = numeric(&args[1])?;
            let (_, in_max) = numeric(&args[2])?;
            let (out_type, out_min) = numeric(&args[3])?;
            let (_, out_max) = numeric(&args[4])?;
            let span = in_max - in_min;
            if span == 0.0 {
                return Err(EvalErrorKind::DivisionByZero);
            }
            make_numeric(
                out_type,
                ((v - in_min) / span) * (out_max - out_min) + out_min,
            )
        }
        FunctionId::Mix => {
            let from = color(&args[0])?;
            let to = color(&args[1])?;
            let (_, t) = numeric(&args[2])?;
            if !(0.0..=1.0).contains(&t) {
                return Err(invalid(2, ArgumentIssue::OutOfRange));
            }
            Ok(Some(TypedValue::Color(mix(from, to, t)?)))
        }
        FunctionId::WithAlpha => {
            let base = color(&args[0])?;
            let (_, alpha) = numeric(&args[1])?;
            if !(0.0..=1.0).contains(&alpha) {
                return Err(invalid(1, ArgumentIssue::OutOfRange));
            }
            let result = Color::new(base.space(), base.r(), base.g(), base.b(), alpha)
                .map_err(color_error)?;
            Ok(Some(TypedValue::Color(result)))
        }
        FunctionId::ToSrgb | FunctionId::ToDisplayP3 => {
            let target = if function == FunctionId::ToSrgb {
                ColorSpace::Srgb
            } else {
                ColorSpace::DisplayP3
            };
            Ok(Some(TypedValue::Color(convert(color(&args[0])?, target)?)))
        }
        FunctionId::Concat => {
            let first = string(&args[0])?;
            let second = string(&args[1])?;
            let len = first
                .len()
                .checked_add(second.len())
                .ok_or(EvalErrorKind::StringTooLong)?;
            if len > MAX_STRING_BYTES {
                return Err(EvalErrorKind::StringTooLong);
            }
            let mut out = String::with_capacity(len);
            out.push_str(first);
            out.push_str(second);
            Ok(Some(TypedValue::String(out)))
        }
        FunctionId::Replace => {
            let text = string(&args[0])?;
            let search = string(&args[1])?;
            let replacement = string(&args[2])?;
            if search.is_empty() {
                return Err(invalid(1, ArgumentIssue::EmptySearch));
            }
            let count = text.matches(search).count();
            let removed = count
                .checked_mul(search.len())
                .ok_or(EvalErrorKind::StringTooLong)?;
            let added = count
                .checked_mul(replacement.len())
                .ok_or(EvalErrorKind::StringTooLong)?;
            let len = (text.len() - removed)
                .checked_add(added)
                .ok_or(EvalErrorKind::StringTooLong)?;
            if len > MAX_STRING_BYTES {
                return Err(EvalErrorKind::StringTooLong);
            }
            Ok(Some(TypedValue::String(text.replace(search, replacement))))
        }
        FunctionId::FormatNumber => {
            let (_, value) = numeric(&args[0])?;
            let (_, digits) = numeric(&args[1])?;
            if digits.fract() != 0.0 {
                return Err(invalid(1, ArgumentIssue::NotInteger));
            }
            if !(0.0..=9.0).contains(&digits) {
                return Err(invalid(1, ArgumentIssue::OutOfRange));
            }
            // 0~9로 확인했으므로 손실 없는 변환입니다.
            let digits = digits as usize;
            let mut text = format!("{value:.digits$}");
            if text.starts_with('-') && text[1..].chars().all(|c| c == '0' || c == '.') {
                text.remove(0);
            }
            Ok(Some(TypedValue::String(text)))
        }
    }
}

fn color(value: &Option<TypedValue>) -> Result<Color, EvalErrorKind> {
    match value {
        Some(TypedValue::Color(color)) => Ok(*color),
        _ => Err(EvalErrorKind::OperandTypeMismatch),
    }
}

fn string(value: &Option<TypedValue>) -> Result<&str, EvalErrorKind> {
    match value {
        Some(TypedValue::String(text)) => Ok(text),
        _ => Err(EvalErrorKind::OperandTypeMismatch),
    }
}

fn color_error(error: ColorError) -> EvalErrorKind {
    match error {
        ColorError::NonFiniteChannel => EvalErrorKind::NonFiniteResult,
        ColorError::AlphaOutOfRange | ColorError::UnknownColorSpace(_) => {
            EvalErrorKind::OperandTypeMismatch
        }
    }
}

/// 색을 `target` 색공간으로 변환합니다(같으면 그대로).
fn convert(color: Color, target: ColorSpace) -> Result<Color, EvalErrorKind> {
    if color.space() == target {
        return Ok(color);
    }
    let source = color.space();
    let linear = [
        source.decode_channel(color.r()),
        source.decode_channel(color.g()),
        source.decode_channel(color.b()),
    ];
    let matrix = match target {
        ColorSpace::Srgb => &P3_TO_SRGB,
        ColorSpace::DisplayP3 => &SRGB_TO_P3,
    };
    let mut out = [0.0f32; 3];
    for (row, slot) in matrix.iter().zip(out.iter_mut()) {
        let value = row[0] * linear[0] + row[1] * linear[1] + row[2] * linear[2];
        *slot = target.encode_channel(value);
    }
    Color::new(target, out[0], out[1], out[2], color.alpha()).map_err(color_error)
}

/// 선형광·premultiplied alpha 혼합.
fn mix(from: Color, to: Color, t: f32) -> Result<Color, EvalErrorKind> {
    let space = from.space();
    let to = convert(to, space)?;
    if t == 0.0 {
        return Ok(from);
    }
    if t == 1.0 {
        return Ok(to);
    }
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let alpha = lerp(from.alpha(), to.alpha()).clamp(0.0, 1.0);
    let channel = |a: f32, b: f32| {
        let (la, lb) = (space.decode_channel(a), space.decode_channel(b));
        let linear = if alpha > 0.0 {
            lerp(la * from.alpha(), lb * to.alpha()) / alpha
        } else {
            lerp(la, lb)
        };
        space.encode_channel(linear)
    };
    Color::new(
        space,
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
        alpha,
    )
    .map_err(color_error)
}
