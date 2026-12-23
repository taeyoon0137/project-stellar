//! resource 응답의 revision과 page cursor (XIX.2.2).
//!
//! 큰 resource(문서 트리)는 한 응답에 전부 보내지 않고 page로 나눕니다. 모든 page 응답 내용에는
//! 그 내용을 만든 revision과 다음 page cursor가 있습니다.
//!
//! - **page 크기**: 기본 [`DEFAULT_PAGE_ITEMS`], 상한 [`MAX_PAGE_ITEMS`]개 item. 그와 별도로 page 내용
//!   JSON이 [`MAX_PAGE_BYTES`]를 넘지 않게 item을 덜 담습니다. 그래서 item이 커도 MCP 메시지 하나가
//!   브리지 메시지 상한([`crate::server::MAX_MESSAGE_BYTES`], 1 MiB)을 넘지 않습니다. 한 item만으로
//!   상한을 넘으면 [`PageError::ItemTooLarge`]입니다.
//! - **cursor**: MCP 명세 2025-11-25 "Pagination"대로 client에게는 불투명한 문자열입니다. 내부 표기는
//!   `p1.<offset>.<resource key>.<revision>`이며, 다른 resource나 다른 revision(그 사이 저장)에서 만든
//!   cursor는 거부합니다. 그 경우 client는 처음 page부터 다시 읽어야 합니다.
//!   Results that also depend on files outside the snapshot append `-<content digest>` ([`content_digest`]) to the
//!   revision, so a cursor from an earlier result is rejected too.
//! - **결과 형태**: `resources/read` 결과 `{"contents":[{"uri","mimeType","text"}]}`이고 `text`가 내용
//!   JSON입니다(MCP Resources "Text Content").

use std::fmt;

use crate::json::{self, JsonNumber, JsonValue};

/// page item 기본 개수·상한·내용 byte 상한(XIX.9.10, `stellar_agent_protocol::limits`).
pub use stellar_agent_protocol::limits::{DEFAULT_PAGE_ITEMS, MAX_PAGE_BYTES, MAX_PAGE_ITEMS};

/// page로 나눌 수 있는 resource 내용.
pub trait PageSource {
    /// resource key(문서 id 등). cursor가 이 값에 묶입니다.
    fn key(&self) -> String;
    /// 내용을 만든 revision 표기(`g0`, `g<n>:<hash>`).
    fn revision_token(&self) -> String;
    /// 내용의 `revision` object.
    fn revision_json(&self) -> JsonValue;
    /// 전체 item 수.
    fn total(&self) -> usize;
    /// `index` item(0..total).
    fn item(&self, index: usize) -> JsonValue;
    /// 기존 resource의 목록 필드 이름을 유지합니다.
    fn items_field(&self) -> &'static str {
        "items"
    }
    /// `revision` 다음에 넣을 resource별 고정 field(예: `document`).
    fn header(&self) -> Vec<(&'static str, JsonValue)> {
        Vec::new()
    }
}

/// page 요청.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageRequest {
    /// 이전 응답의 `next_cursor`(첫 page면 `None`).
    pub cursor: Option<String>,
    /// 요청 item 수(`None`이면 기본값).
    pub limit: Option<usize>,
}

/// page 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageError {
    /// limit이 1..=[`MAX_PAGE_ITEMS`] 밖입니다.
    InvalidLimit,
    /// cursor 형식이 틀렸습니다.
    InvalidCursor,
    /// 다른 resource의 cursor입니다.
    ForeignCursor,
    /// cursor를 만든 뒤 revision이 바뀌었습니다.
    StaleCursor,
    /// cursor offset이 범위를 넘습니다.
    CursorOutOfRange,
    /// item 하나가 page byte 상한을 넘습니다.
    ItemTooLarge {
        /// item 위치.
        index: usize,
    },
}

impl fmt::Display for PageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageError::InvalidLimit => {
                write!(f, "limit은 1..={MAX_PAGE_ITEMS} 범위여야 합니다")
            }
            PageError::InvalidCursor => f.write_str("cursor 형식이 올바르지 않습니다"),
            PageError::ForeignCursor => f.write_str("다른 resource의 cursor입니다"),
            PageError::StaleCursor => {
                f.write_str("cursor를 만든 뒤 revision이 바뀌었습니다. 첫 page부터 다시 읽으세요")
            }
            PageError::CursorOutOfRange => f.write_str("cursor가 범위를 넘습니다"),
            PageError::ItemTooLarge { index } => {
                write!(
                    f,
                    "item {index}이 page 크기 상한({MAX_PAGE_BYTES} bytes)을 넘습니다"
                )
            }
        }
    }
}

impl std::error::Error for PageError {}

/// 해석한 cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cursor {
    offset: usize,
    key: String,
    revision: String,
}

fn encode_cursor(offset: usize, key: &str, revision: &str) -> String {
    format!("p1.{offset}.{key}.{revision}")
}

fn decode_cursor(text: &str) -> Result<Cursor, PageError> {
    let rest = text.strip_prefix("p1.").ok_or(PageError::InvalidCursor)?;
    let mut parts = rest.splitn(3, '.');
    let offset = parts.next().ok_or(PageError::InvalidCursor)?;
    let key = parts.next().ok_or(PageError::InvalidCursor)?;
    let revision = parts.next().ok_or(PageError::InvalidCursor)?;
    let canonical = !offset.is_empty()
        && offset.bytes().all(|b| b.is_ascii_digit())
        && (offset == "0" || !offset.starts_with('0'));
    if !canonical || key.is_empty() || revision.is_empty() {
        return Err(PageError::InvalidCursor);
    }
    Ok(Cursor {
        offset: offset.parse().map_err(|_| PageError::InvalidCursor)?,
        key: key.to_string(),
        revision: revision.to_string(),
    })
}

fn count(n: usize) -> JsonValue {
    JsonValue::Number(JsonNumber::from_u64(u64::try_from(n).unwrap_or(u64::MAX)))
}

/// 내용 로드 전에도 가능한 limit·resource·revision 검사. 반환값은 (offset, limit)입니다.
pub fn validate_request(
    key: &str,
    revision: &str,
    request: &PageRequest,
) -> Result<(usize, usize), PageError> {
    validate_with(key, request, |cursor| cursor == revision)
}

/// [`validate_request`] before loading a result whose token carries a [`content_digest`]. Only the snapshot revision is
/// known here. [`build_page`] compares the whole token.
pub(crate) fn validate_before_digest(
    key: &str,
    revision: &str,
    request: &PageRequest,
) -> Result<(), PageError> {
    validate_with(key, request, |cursor| {
        cursor
            .strip_prefix(revision)
            .is_some_and(|rest| rest.starts_with('-'))
    })
    .map(|_| ())
}

/// Digest of everything a source can return. Cursors live for one session, so a hash that is stable within the process
/// is enough.
pub(crate) fn content_digest(source: &dyn PageSource) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    json::write(&JsonValue::object(source.header())).hash(&mut hasher);
    for index in 0..source.total() {
        json::write(&source.item(index)).hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

fn validate_with(
    key: &str,
    request: &PageRequest,
    is_current: impl Fn(&str) -> bool,
) -> Result<(usize, usize), PageError> {
    let limit = request.limit.unwrap_or(DEFAULT_PAGE_ITEMS);
    if limit == 0 || limit > MAX_PAGE_ITEMS {
        return Err(PageError::InvalidLimit);
    }
    let offset = match &request.cursor {
        None => 0,
        Some(text) => {
            let cursor = decode_cursor(text)?;
            if cursor.key != key {
                return Err(PageError::ForeignCursor);
            }
            if !is_current(&cursor.revision) {
                return Err(PageError::StaleCursor);
            }
            if cursor.offset == 0 {
                return Err(PageError::CursorOutOfRange);
            }
            cursor.offset
        }
    };
    Ok((offset, limit))
}

/// page 하나의 내용 JSON을 만듭니다.
pub fn build_page(source: &dyn PageSource, request: &PageRequest) -> Result<JsonValue, PageError> {
    let key = source.key();
    let revision = source.revision_token();
    let (offset, limit) = validate_request(&key, &revision, request)?;
    let total = source.total();
    if request.cursor.is_some() && offset >= total {
        return Err(PageError::CursorOutOfRange);
    }
    let end_by_count = offset.saturating_add(limit).min(total);
    // header 크기 + item 크기 합이 상한을 넘지 않게 담습니다(쉼표 1 byte 포함 추정, 아래에서 재확인).
    let mut fields = vec![("revision", source.revision_json())];
    fields.extend(source.header());
    let skeleton = {
        let mut f = fields.clone();
        f.extend([
            ("total", count(total)),
            ("offset", count(offset)),
            ("limit", count(limit)),
            (source.items_field(), JsonValue::Array(Vec::new())),
            (
                "next_cursor",
                JsonValue::string(encode_cursor(total, &key, &revision)),
            ),
        ]);
        json::write(&JsonValue::object(f)).len()
    };
    let mut items = Vec::new();
    let mut used = skeleton;
    let mut index = offset;
    while index < end_by_count {
        let item = source.item(index);
        let size = json::write(&item).len() + usize::from(!items.is_empty());
        if used + size > MAX_PAGE_BYTES {
            if items.is_empty() {
                return Err(PageError::ItemTooLarge { index });
            }
            break;
        }
        used += size;
        items.push(item);
        index += 1;
    }
    let next = (index < total).then(|| encode_cursor(index, &key, &revision));
    fields.extend([
        ("total", count(total)),
        ("offset", count(offset)),
        ("limit", count(limit)),
        (source.items_field(), JsonValue::Array(items)),
        (
            "next_cursor",
            next.map_or(JsonValue::Null, JsonValue::string),
        ),
    ]);
    Ok(JsonValue::object(fields))
}

/// `resources/read` 결과: 내용 JSON 한 개를 text content로 감쌉니다.
pub fn read_result(uri: &str, content: &JsonValue) -> JsonValue {
    JsonValue::object(vec![(
        "contents",
        JsonValue::Array(vec![JsonValue::object(vec![
            ("uri", JsonValue::string(uri)),
            ("mimeType", JsonValue::string(super::resources::MIME_JSON)),
            ("text", JsonValue::string(json::write(content))),
        ])]),
    )])
}

/// Decodes `%XX`. Returns `None` for a malformed escape or a result that is not UTF-8.
fn percent_decoded(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let mut digit = || (bytes.next()? as char).to_digit(16);
        let (high, low) = (digit()?, digit()?);
        out.push((high * 16 + low) as u8);
    }
    String::from_utf8(out).ok()
}

/// Parses a page resource URI query (`?cursor=..&limit=..`) and rejects other or repeated keys. URI template expansion
/// (RFC 6570) turns `:` in a cursor into `%3A`, so the value is percent-decoded.
pub fn parse_page_query(uri: &str) -> Result<(String, PageRequest), PageError> {
    let (base, query) = match uri.split_once('?') {
        None => return Ok((uri.to_string(), PageRequest::default())),
        Some(pair) => pair,
    };
    let mut request = PageRequest::default();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').ok_or(PageError::InvalidCursor)?;
        match key {
            "cursor" if request.cursor.is_none() && !value.is_empty() => {
                request.cursor = Some(percent_decoded(value).ok_or(PageError::InvalidCursor)?);
            }
            "limit" if request.limit.is_none() => {
                let canonical = !value.is_empty()
                    && value.bytes().all(|b| b.is_ascii_digit())
                    && !value.starts_with('0');
                if !canonical {
                    return Err(PageError::InvalidLimit);
                }
                request.limit = Some(value.parse().map_err(|_| PageError::InvalidLimit)?);
            }
            "limit" => return Err(PageError::InvalidLimit),
            _ => return Err(PageError::InvalidCursor),
        }
    }
    Ok((base.to_string(), request))
}
