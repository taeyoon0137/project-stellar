//! 텍스트 원본의 식 문장과 값 리터럴(ADR-0161).
//!
//! 문법(연산자·참조·함수·node id 표기)은 `stellar_expressions::text`가 정하고, 이 모듈은 그 문법이 호출자에게 맡긴 값
//! 리터럴을 텍스트 원본의 값 문법으로 채웁니다. 수·길이·백분율·각도·시간·색은 다른 원본 줄과 같은 CSS 정규 표기
//! (`css` 모듈, 문서 CSS 값 formatter)이고, 나머지는 아래 생성자 리터럴입니다.
//!
//! | 값 | 리터럴 | 예 |
//! |---|---|---|
//! | 불리언·문자열·enum·null | 식 문법 | `true`, `"OK"`, `enum(3329) 1`, `null(length)` |
//! | 수·길이·백분율·각도·시간 | CSS 정규 표기 | `0.5`, `16px`, `50%`, `45deg`, `200ms` |
//! | 색 | CSS 정규 표기 | `#ff0000`, `color(display-p3 0.25 0.5 1 / 0.75)` |
//! | 그라디언트 | `gradient(<색> <위치> <stop id>, …)` 저장 순서 | `gradient(#ff0000 0 <id>, #0000ff 1 <id>)` |
//! | 그림자 | `shadow(<x> <y> <blur> <색>)` | `shadow(0px 2px 4px #00000040)` |
//! | resource 참조 | `resource(<StableId>)` | |
//! | typography | `typography(<longhand>: <값>; …)` Text style 표의 일곱 longhand | `typography(font-family: "Inter"; font-size: 16px; …)` |
//! | 해석할 수 없는 typography | `typography_bytes(<원본 bytes hex>)` | 앱이 모르는 형식을 보존하는 경우만 |
//!
//! `typography_bytes`는 typography 원본 bytes를 앱이 해석하지 못하거나(모르는 이전 형식) 고정 글꼴 face를 가리켜 Text
//! style 표 문법으로 쓸 수 없을 때만 씁니다. 해석할 수 있는 값에는 쓰지 않습니다(값 하나 = 표기 하나).

use stellar_core_types::gradient::{Gradient, GradientStop};
use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::shadow::{BlurRadius, Shadow};
use stellar_core_types::typed_value::{ResourceRef, TypedValue, TypographyValue};
use stellar_core_types::value::{Angle, Duration, FiniteF32, Length, Percentage, Vec2};
use stellar_document::expressions::ast::{ExprNodeId, ExpressionAst};
use stellar_document::expressions::text::{self as expression_text, LiteralSyntax};

use super::super::text_codec::document_font::{parse_typography, typography};
use super::super::text_codec::scalar;
use super::super::text_source::TextSourceError;
use super::css::{self, invalid};
use super::node::typed_value;
use crate::yaml::YamlValue;

/// 텍스트 원본의 값 리터럴 표기.
pub(crate) struct SourceLiterals;

fn error(e: TextSourceError) -> String {
    e.to_string()
}

fn constructor<'a>(token: &'a str, name: &str) -> Option<&'a str> {
    token
        .strip_prefix(name)?
        .strip_prefix('(')?
        .strip_suffix(')')
}

fn gradient_text(gradient: &Gradient) -> String {
    let stops: Vec<String> = gradient
        .stops()
        .iter()
        .map(|stop| {
            format!(
                "{} {} {}",
                css::color(stop.color()),
                css::number(stop.position()),
                css::id(stop.id())
            )
        })
        .collect();
    format!("gradient({})", stops.join(", "))
}

fn parse_gradient(inner: &str) -> Result<Gradient, TextSourceError> {
    let mut stops = Vec::new();
    if !inner.is_empty() {
        for stop in inner.split(", ") {
            let mut parts = stop.rsplitn(3, ' ');
            let (Some(id), Some(position), Some(color)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(invalid(format!(
                    "그라디언트 stop은 `<색> <위치> <id>`입니다: {stop}"
                )));
            };
            stops.push(
                GradientStop::new(
                    css::parse_id(id)?,
                    css::parse_number(position)?,
                    css::parse_color(color)?,
                )
                .map_err(invalid)?,
            );
        }
    }
    Ok(Gradient::new(stops))
}

fn shadow_text(shadow: &Shadow) -> String {
    format!(
        "shadow({} {} {} {})",
        css::px(shadow.offset().x()),
        css::px(shadow.offset().y()),
        css::px(shadow.blur().get()),
        css::color(shadow.color())
    )
}

fn parse_shadow(inner: &str) -> Result<Shadow, TextSourceError> {
    let mut parts = inner.splitn(4, ' ');
    let (Some(x), Some(y), Some(blur), Some(color)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid("그림자는 `shadow(<x> <y> <blur> <색>)`입니다"));
    };
    Ok(Shadow::new(
        Vec2::new(css::parse_px(x)?, css::parse_px(y)?).map_err(invalid)?,
        BlurRadius::new(css::parse_px(blur)?).map_err(invalid)?,
        css::parse_color(color)?,
    ))
}

/// typography를 Text style 표 longhand로 씁니다. 표 문법으로 정확히 왕복하지 않으면 `None`.
fn typography_text(value: &TypographyValue) -> Option<String> {
    let record = value.record().ok()?;
    if TypographyValue::from_record(&record).ok()?.as_bytes() != value.as_bytes() {
        return None;
    }
    let mapping = typography(StableId::NIL, &record).ok()?;
    let entries = mapping.as_mapping()?;
    let mut parts = Vec::new();
    for (key, value) in entries {
        let key = key.as_scalar()?;
        if key == "id" {
            continue;
        }
        parts.push(format!("{key}: {}", value.as_scalar()?));
    }
    Some(format!("typography({})", parts.join("; ")))
}

/// `; `로 나눕니다(큰따옴표 안은 나누지 않음).
fn split_longhands(inner: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_string = false;
    let mut escaped = false;
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == b';' && bytes.get(i + 1) == Some(&b' ') {
            parts.push(&inner[start..i]);
            start = i + 2;
            i += 1;
        }
        i += 1;
    }
    parts.push(&inner[start..]);
    parts
}

fn parse_typography_text(inner: &str) -> Result<TypographyValue, TextSourceError> {
    // 표 읽기 함수는 resource id를 요구하므로 자리 id를 넣고 읽습니다.
    let mut entries = vec![(scalar("id"), scalar(css::id(StableId::new_v7(1, 0, 1))))];
    for part in split_longhands(inner) {
        let (key, value) = part
            .split_once(": ")
            .ok_or_else(|| invalid(format!("typography longhand는 `이름: 값`입니다: {part}")))?;
        entries.push((scalar(key), scalar(value)));
    }
    let (_, record) = parse_typography(&YamlValue::Mapping(entries))?;
    TypographyValue::from_record(&record).map_err(invalid)
}

impl LiteralSyntax for SourceLiterals {
    fn format_value(&self, value: &TypedValue) -> Result<String, String> {
        Ok(match value {
            TypedValue::Number(_)
            | TypedValue::Length(_)
            | TypedValue::Percentage(_)
            | TypedValue::Angle(_)
            | TypedValue::Duration(_)
            | TypedValue::Color(_) => typed_value(value).map_err(error)?.1,
            TypedValue::Gradient(gradient) => gradient_text(gradient),
            TypedValue::Shadow(shadow) => shadow_text(shadow),
            TypedValue::ResourceRef(resource) => format!("resource({})", css::id(resource.id())),
            TypedValue::Typography(typography) => {
                typography_text(typography).unwrap_or_else(|| {
                    format!("typography_bytes({})", css::hex(typography.as_bytes()))
                })
            }
            TypedValue::Boolean(_) | TypedValue::String(_) | TypedValue::Enum(_) => {
                return Err("불리언·문자열·enum은 식 문법 리터럴입니다".into())
            }
        })
    }

    fn parse_value(&self, token: &str) -> Result<TypedValue, String> {
        parse_source_value(token).map_err(error)
    }
}

fn parse_source_value(token: &str) -> Result<TypedValue, TextSourceError> {
    let finite = |v: f32| FiniteF32::new(v).map_err(invalid);
    Ok(if let Some(inner) = constructor(token, "gradient") {
        TypedValue::Gradient(parse_gradient(inner)?)
    } else if let Some(inner) = constructor(token, "shadow") {
        TypedValue::Shadow(parse_shadow(inner)?)
    } else if let Some(inner) = constructor(token, "resource") {
        TypedValue::ResourceRef(ResourceRef::new(css::parse_id(inner)?))
    } else if let Some(inner) = constructor(token, "typography") {
        TypedValue::Typography(parse_typography_text(inner)?)
    } else if let Some(inner) = constructor(token, "typography_bytes") {
        let value = TypographyValue::new(css::parse_hex(inner)?);
        if typography_text(&value).is_some() {
            return Err(invalid(
                "해석할 수 있는 typography는 `typography(…)`로 씁니다",
            ));
        }
        TypedValue::Typography(value)
    } else if token.starts_with('#') || token.starts_with("color(") {
        TypedValue::Color(css::parse_color(token)?)
    } else if token.ends_with("px") {
        TypedValue::Length(Length::new(css::parse_px(token)?).map_err(invalid)?)
    } else if token.ends_with("deg") {
        TypedValue::Angle(Angle::new(css::parse_deg(token)?).map_err(invalid)?)
    } else if token.ends_with("ms") {
        TypedValue::Duration(Duration::new(css::parse_ms(token)?).map_err(invalid)?)
    } else if token.ends_with('%') {
        TypedValue::Percentage(Percentage::new(css::parse_percent(token)?).map_err(invalid)?)
    } else {
        TypedValue::Number(finite(css::parse_number(token)?)?)
    })
}

/// 식 문장 `text`의 오류. 위치는 파일 줄·열과 같이 1부터 센 문자 열입니다(ADR-0149 결정 2). 문법 모듈의 오류 위치는
/// 0부터 센 byte offset이라 여기서 바꿉니다.
fn text_error(text: &str, e: expression_text::TextError) -> TextSourceError {
    let column = text
        .char_indices()
        .take_while(|(offset, _)| *offset < e.at)
        .count()
        + 1;
    invalid(format!("식 문장 {column}번째 문자: {}", e.message))
}

/// 식 하나의 정규 식 문장(root id는 따로 씀). 문장으로 쓸 수 없는 식(깊이 상한 초과 등)은 `Unsupported`입니다.
pub fn formula(ast: &ExpressionAst) -> Result<String, TextSourceError> {
    expression_text::format(ast, &SourceLiterals).map_err(super::css::unsupported)
}

/// 정규 식 문장 하나를 root id `root`로 읽습니다.
pub fn parse_formula(root: StableId, text: &str) -> Result<ExpressionAst, TextSourceError> {
    expression_text::parse_canonical(text, ExprNodeId::new(root), &SourceLiterals)
        .map_err(|e| text_error(text, e))
}

/// 값 하나의 리터럴(불리언·문자열·enum 포함 모든 값 타입).
pub fn literal(value: &TypedValue) -> Result<String, TextSourceError> {
    expression_text::value_literal(value, &SourceLiterals).map_err(invalid)
}

/// [`literal`]의 역(정규형만 받음).
pub fn parse_literal(text: &str) -> Result<TypedValue, TextSourceError> {
    expression_text::parse_value_literal(text, &SourceLiterals).map_err(|e| text_error(text, e))
}

/// 속성 경로 문장(`<root> 0x0108 … [3]`).
pub fn path(path: &PropertyPath) -> String {
    expression_text::path_text(path)
}

/// [`path`]의 역(정규형만 받음).
pub fn parse_path(text: &str) -> Result<PropertyPath, TextSourceError> {
    expression_text::parse_path_text(text).map_err(|e| text_error(text, e))
}

/// 줄 앞의 속성 경로와 남은 문장(`<경로> = <값>` 줄용). 경로 끝은 경로 문법으로 찾으므로 경로 끝 문자열 key 안의
/// ` = `에서 줄을 나누지 않습니다.
pub fn parse_path_prefix(text: &str) -> Result<(PropertyPath, &str), TextSourceError> {
    expression_text::parse_path_prefix(text).map_err(|e| text_error(text, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_core_types::color::{Color, ColorSpace};
    use stellar_core_types::typed_value::EnumValue;
    use stellar_core_types::typography::{Family, FontSize, Typography};

    fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0x0f, n)
    }

    /// 모든 값 타입이 리터럴로 왕복하고, 같은 값은 같은 문장입니다. 정규형이 아닌 표기는 거부합니다.
    #[test]
    fn every_value_type_has_a_readable_literal() {
        let p3 = Color::new(ColorSpace::DisplayP3, 0.25, 0.5, 1.0, 0.75).unwrap();
        let red = Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap();
        let typography = Typography {
            families: vec![Family {
                name: "Inter; Display".into(),
                face: None,
            }],
            size: FontSize::Subpixels(16 * 64),
            ..Typography::default()
        };
        let values = [
            (TypedValue::Boolean(true), "true".to_owned()),
            (TypedValue::String("a \"b\"".into()), "\"a \\\"b\\\"\"".to_owned()),
            (
                TypedValue::Enum(EnumValue::new(3329, 1)),
                "enum(3329) 1".to_owned(),
            ),
            (TypedValue::Number(FiniteF32::new(0.5).unwrap()), "0.5".to_owned()),
            (TypedValue::Length(Length::new(-16.0).unwrap()), "-16px".to_owned()),
            (TypedValue::Percentage(Percentage::new(50.0).unwrap()), "50%".to_owned()),
            (TypedValue::Angle(Angle::new(45.0).unwrap()), "45deg".to_owned()),
            (TypedValue::Duration(Duration::new(200.0).unwrap()), "200ms".to_owned()),
            (TypedValue::Color(red), "#ff0000".to_owned()),
            (
                TypedValue::Color(p3),
                "color(display-p3 0.25 0.5 1 / 0.75)".to_owned(),
            ),
            (
                TypedValue::Gradient(Gradient::new(vec![
                    GradientStop::new(sid(2), 1.0, p3).unwrap(),
                    GradientStop::new(sid(1), 0.0, red).unwrap(),
                ])),
                format!(
                    "gradient(color(display-p3 0.25 0.5 1 / 0.75) 1 {}, #ff0000 0 {})",
                    sid(2),
                    sid(1)
                ),
            ),
            (TypedValue::Gradient(Gradient::new(Vec::new())), "gradient()".to_owned()),
            (
                TypedValue::Shadow(Shadow::new(
                    Vec2::new(0.0, 2.0).unwrap(),
                    BlurRadius::new(4.0).unwrap(),
                    red,
                )),
                "shadow(0px 2px 4px #ff0000)".to_owned(),
            ),
            (
                TypedValue::ResourceRef(ResourceRef::new(sid(3))),
                format!("resource({})", sid(3)),
            ),
            (
                TypedValue::Typography(TypographyValue::from_record(&typography).unwrap()),
                "typography(font-family: \"Inter; Display\"; font-size: 16px; font-stretch: 100%; \
                 font-style: normal; font-weight: 400; letter-spacing: normal; line-height: normal)"
                    .to_owned(),
            ),
            (
                TypedValue::Typography(TypographyValue::new(vec![1, 2, 3])),
                "typography_bytes(010203)".to_owned(),
            ),
        ];
        for (value, text) in values {
            assert_eq!(literal(&value).unwrap(), text);
            assert_eq!(parse_literal(&text).unwrap(), value, "{text}");
        }
        for bad in [
            "16.0px",
            "#FF0000",
            "color(srgb 1 0 0)",
            "enum(07) 1",
            "resource(x)",
            "gradient(#ff0000 0)",
        ] {
            assert!(parse_literal(bad).is_err(), "{bad}");
        }
        // 해석할 수 있는 typography를 bytes로 쓰면 거부합니다(값 하나 = 표기 하나).
        let readable = TypographyValue::from_record(&Typography::default()).unwrap();
        let bytes = format!("typography_bytes({})", css::hex(readable.as_bytes()));
        assert!(parse_literal(&bytes).is_err());
    }

    /// 검증 기준(ADR-0161 Security): 텍스트 원본의 값 리터럴 표기(CSS 값·생성자 리터럴)까지 거치는 읽기 함수
    /// (`parse_formula`, `parse_literal`, `parse_path`, `parse_path_prefix`)는 문법 조각을 무작위로 이어 붙인 문장 10만 개에서
    /// panic하지 않습니다.
    #[test]
    fn malformed_source_text_returns_errors_without_panicking() {
        let uuid = css::id(sid(9));
        let fragments: Vec<String> = [
            "(",
            ")",
            "null(",
            "enum(",
            "enum(3329) 1",
            "length",
            "1",
            "-",
            "-1",
            ".5",
            "16px",
            "16.0px",
            "50%",
            "45deg",
            "200ms",
            "#",
            "#ff0000",
            "#00000040",
            "color(display-p3 ",
            "0.25 0.5 1",
            " / ",
            "0.75",
            "\"",
            "\\",
            "\\u{",
            "}",
            "{token ",
            "{property ",
            "{env viewport_width}",
            " 0x0108",
            " [",
            "]",
            "^",
            "@",
            ", ",
            " => ",
            "else",
            "if(",
            "match(",
            "abs(",
            "not ",
            " + ",
            " * ",
            " == ",
            "true",
            " ",
            "gradient(",
            "shadow(",
            "0px 2px 4px ",
            "typography(",
            "font-family: \"Inter\"",
            "; ",
            "font-size: 16px",
            "typography_bytes(",
            "0102",
            "010",
            "resource(",
            "한",
            "é",
            "\u{0}",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain([uuid.clone(), format!("^{uuid}"), format!("@{uuid}")])
        .collect();
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let mut panicked = Vec::new();
        for _ in 0..100_000 {
            let mut text = String::new();
            for _ in 0..1 + below(10) {
                text.push_str(&fragments[below(fragments.len())]);
            }
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = parse_formula(sid(1), &text);
                let _ = parse_literal(&text);
                let _ = parse_path(&text);
                let _ = parse_path_prefix(&text);
            }));
            if outcome.is_err() {
                panicked.push(text);
            }
        }
        assert!(
            panicked.is_empty(),
            "panic {}건, 처음 다섯: {:?}",
            panicked.len(),
            &panicked[..panicked.len().min(5)]
        );
    }
}
