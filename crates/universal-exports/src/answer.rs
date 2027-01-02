//! Content negotiation for Universal Exports' user routes: guatiao wire for our own clients,
//! JSON, YAML or TOML for outside callers, and Markdown for document routes.
//!
//! Every encoding and decoding goes through `guatiao::value::wire` and `guatiao_serde::text`.
//! With no `Accept` header (or a wildcard), JSON is answered so existing clients keep working.

use ai6::wire::link::GUATIAO_MEDIA_TYPE;
use axum::body::Bytes;
use axum::extract::{FromRequest, OptionalFromRequest, Request};
use axum::http::header::{ACCEPT, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use guatiao::{Alloc, FromValue, Schema, ToValue, Value};
use guatiao_serde::Presentation;

pub(crate) const JSON_MEDIA_TYPE: &str = "application/json";
pub(crate) const YAML_MEDIA_TYPE: &str = "application/yaml";
pub(crate) const TOML_MEDIA_TYPE: &str = "application/toml";
const MARKDOWN_CONTENT_TYPE: &str = "text/markdown; charset=utf-8";

/// One media type the gateway speaks on its user routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    Guatiao,
    Yaml,
    Toml,
    Markdown,
}

impl Format {
    const DATA: [Self; 4] = [Self::Json, Self::Guatiao, Self::Yaml, Self::Toml];
    const DOCUMENT: [Self; 5] = [
        Self::Json,
        Self::Guatiao,
        Self::Yaml,
        Self::Toml,
        Self::Markdown,
    ];

    fn pair(self) -> (&'static str, &'static str) {
        match self {
            Self::Json => ("application", "json"),
            Self::Guatiao => ("application", "vnd.ai6.guatiao"),
            Self::Yaml => ("application", "yaml"),
            Self::Toml => ("application", "toml"),
            Self::Markdown => ("text", "markdown"),
        }
    }

    fn content_type(self) -> HeaderValue {
        HeaderValue::from_static(match self {
            Self::Json => JSON_MEDIA_TYPE,
            Self::Guatiao => GUATIAO_MEDIA_TYPE,
            Self::Yaml => YAML_MEDIA_TYPE,
            Self::Toml => TOML_MEDIA_TYPE,
            Self::Markdown => MARKDOWN_CONTENT_TYPE,
        })
    }

    fn from_content_type(header: &str) -> Option<Self> {
        let media = header.split(';').next()?.trim();
        let (ty, sub) = media.split_once('/')?;
        let (ty, sub) = (ty.trim(), sub.trim());
        if !ty.eq_ignore_ascii_case("application") {
            return None;
        }
        if sub.eq_ignore_ascii_case("vnd.ai6.guatiao") {
            Some(Self::Guatiao)
        } else if sub.eq_ignore_ascii_case("json")
            || (sub.len() > 5 && sub[sub.len() - 5..].eq_ignore_ascii_case("+json"))
        {
            Some(Self::Json)
        } else if sub.eq_ignore_ascii_case("yaml") {
            Some(Self::Yaml)
        } else if sub.eq_ignore_ascii_case("toml") {
            Some(Self::Toml)
        } else {
            None
        }
    }
}

/// One parsed media range from an `Accept` header.
struct Range<'a> {
    index: usize,
    ty: &'a str,
    sub: &'a str,
    specificity: u8,
    q: u16,
}

/// Parses an RFC 9110 quality value (`0`..=`1`, up to 3 decimal digits) into permille.
fn parse_q(raw: &str) -> Option<u16> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (whole, frac) = match raw.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (raw, None),
    };
    match whole {
        "1" => {
            if let Some(frac) = frac
                && (frac.len() > 3 || !frac.bytes().all(|b| b == b'0'))
            {
                return None;
            }
            Some(1000)
        }
        "0" => {
            let Some(frac) = frac else {
                return Some(0);
            };
            if frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let mut permille: u16 = 0;
            let mut scale: u16 = 100;
            for b in frac.bytes() {
                permille += u16::from(b - b'0') * scale;
                scale /= 10;
            }
            Some(permille)
        }
        _ => None,
    }
}

/// Parses all `Accept` headers into media ranges. `Ok(None)` means no `Accept` header was sent.
fn parse_accept(headers: &HeaderMap) -> Result<Option<Vec<Range<'_>>>, ()> {
    let mut saw_any = false;
    let mut ranges = Vec::new();
    let mut index = 0usize;
    for value in headers.get_all(ACCEPT) {
        let text = value.to_str().map_err(|_| ())?;
        if text.trim().is_empty() {
            continue;
        }
        saw_any = true;
        for part in text.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let mut segments = part.split(';');
            let media = segments.next().unwrap_or("").trim();
            let Some((ty, sub)) = media.split_once('/') else {
                index += 1;
                continue;
            };
            let (ty, sub) = (ty.trim(), sub.trim());
            if ty.is_empty() || sub.is_empty() || sub.contains('/') || (ty == "*" && sub != "*") {
                index += 1;
                continue;
            }
            let specificity = if ty == "*" {
                0
            } else if sub == "*" {
                1
            } else {
                2
            };
            let mut q = 1000u16;
            let mut valid = true;
            for param in segments {
                let param = param.trim();
                if let Some((key, val)) = param.split_once('=')
                    && key.trim().eq_ignore_ascii_case("q")
                {
                    match parse_q(val) {
                        Some(parsed) => q = parsed,
                        None => valid = false,
                    }
                    break;
                }
            }
            if valid {
                ranges.push(Range {
                    index,
                    ty,
                    sub,
                    specificity,
                    q,
                });
            }
            index += 1;
        }
    }
    if !saw_any {
        return Ok(None);
    }
    Ok(Some(ranges))
}

/// Offered formats ranked by `Accept` preference; empty when nothing is acceptable.
fn negotiate(headers: &HeaderMap, offered: &[Format]) -> Vec<Format> {
    let Ok(parsed) = parse_accept(headers) else {
        return Vec::new();
    };
    let Some(ranges) = parsed else {
        return vec![Format::Json];
    };
    let mut ranked: Vec<(u16, u8, usize, usize, Format)> = Vec::new();
    for (server_rank, &format) in offered.iter().enumerate() {
        let (f_ty, f_sub) = format.pair();
        let mut best: Option<(u8, u16, usize)> = None;
        for range in &ranges {
            let matches = (range.ty == "*" && range.sub == "*")
                || (range.ty.eq_ignore_ascii_case(f_ty) && range.sub == "*")
                || (range.ty.eq_ignore_ascii_case(f_ty) && range.sub.eq_ignore_ascii_case(f_sub));
            if !matches {
                continue;
            }
            // Most specific range governs; at equal specificity, highest q then earliest range.
            let replace = match best {
                None => true,
                Some((spec, q, idx)) => {
                    range.specificity > spec
                        || (range.specificity == spec
                            && (range.q > q || (range.q == q && range.index < idx)))
                }
            };
            if replace {
                best = Some((range.specificity, range.q, range.index));
            }
        }
        if let Some((spec, q, idx)) = best
            && q > 0
        {
            ranked.push((q, spec, idx, server_rank, format));
        }
    }
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    ranked.into_iter().map(|(_, _, _, _, f)| f).collect()
}

fn vary_accept() -> (axum::http::header::HeaderName, HeaderValue) {
    (VARY, HeaderValue::from_static("accept"))
}

fn not_acceptable() -> Response {
    (
        StatusCode::NOT_ACCEPTABLE,
        [vary_accept()],
        "requested media type is not acceptable",
    )
        .into_response()
}

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [vary_accept()],
        "gateway operation failed",
    )
        .into_response()
}

fn encode_response(status: StatusCode, format: Format, value: &Value) -> Result<Response, bool> {
    let body = match format {
        Format::Guatiao => guatiao::value::wire::to_bytes(value).map_err(|_| false)?,
        Format::Json => guatiao_serde::text::json::to_string(value, Presentation::new())
            .map_err(|_| false)?
            .into_bytes(),
        Format::Yaml => guatiao_serde::text::yaml::to_string(value, Presentation::new())
            .map_err(|_| false)?
            .into_bytes(),
        Format::Toml => match guatiao_serde::text::toml::to_string(value, Presentation::new()) {
            Ok(text) => text.into_bytes(),
            // TOML has no top-level lists or nulls; signal caller to try another format or 406.
            Err(guatiao_serde::Error::Unsupported { .. } | guatiao_serde::Error::Format { .. }) => {
                return Err(true);
            }
            Err(_) => return Err(false),
        },
        Format::Markdown => return Err(true),
    };
    Ok((
        status,
        [(CONTENT_TYPE, format.content_type()), vary_accept()],
        body,
    )
        .into_response())
}

/// Answers `200 OK` with `value` in the format `accept` asks for: guatiao wire, JSON, YAML or
/// TOML, defaulting to JSON when no `Accept` header is sent.
pub(crate) fn answer<T: ToValue + Schema>(accept: &HeaderMap, value: &T) -> Response {
    answer_status(StatusCode::OK, accept, value)
}

/// Answers `status` with `value` in the negotiated format.
pub(crate) fn answer_status<T: ToValue + Schema>(
    status: StatusCode,
    accept: &HeaderMap,
    value: &T,
) -> Response {
    let formats = negotiate(accept, &Format::DATA);
    if formats.is_empty() {
        return not_acceptable();
    }
    let Ok(val) = value.to_value() else {
        return internal_error();
    };
    for format in formats {
        match encode_response(status, format, &val) {
            Ok(response) => return response,
            Err(true) => continue,
            Err(false) => return internal_error(),
        }
    }
    not_acceptable()
}

/// Whether `accept` prefers `text/markdown` over the data formats.
#[cfg(test)]
pub(crate) fn prefers_markdown(accept: &HeaderMap) -> bool {
    negotiate(accept, &Format::DOCUMENT).first() == Some(&Format::Markdown)
}

/// Answers a document route: `text/markdown` when `accept` prefers it, otherwise `value` in the
/// negotiated data format (guatiao wire, JSON, YAML or TOML, defaulting to JSON).
pub(crate) fn answer_document<T: ToValue + Schema>(
    accept: &HeaderMap,
    value: &T,
    markdown: &str,
) -> Response {
    let formats = negotiate(accept, &Format::DOCUMENT);
    if formats.is_empty() {
        return not_acceptable();
    }
    if formats[0] == Format::Markdown {
        return (
            StatusCode::OK,
            [
                (CONTENT_TYPE, Format::Markdown.content_type()),
                vary_accept(),
            ],
            markdown.to_owned(),
        )
            .into_response();
    }
    let Ok(val) = value.to_value() else {
        return internal_error();
    };
    for format in formats {
        if format == Format::Markdown {
            return (
                StatusCode::OK,
                [
                    (CONTENT_TYPE, Format::Markdown.content_type()),
                    vary_accept(),
                ],
                markdown.to_owned(),
            )
                .into_response();
        }
        match encode_response(StatusCode::OK, format, &val) {
            Ok(response) => return response,
            Err(true) => continue,
            Err(false) => return internal_error(),
        }
    }
    not_acceptable()
}

/// Why a negotiated request body was refused.
#[derive(Debug)]
pub(crate) struct InputRejection {
    status: StatusCode,
    message: String,
}

impl InputRejection {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for InputRejection {
    fn into_response(self) -> Response {
        (self.status, self.message).into_response()
    }
}

/// Decodes a request body from `bytes` according to `content_type`.
pub(crate) fn decode_input<T: FromValue + Schema>(
    content_type: Option<&str>,
    bytes: &[u8],
) -> Result<T, InputRejection> {
    let format = content_type
        .and_then(Format::from_content_type)
        .ok_or_else(|| {
            InputRejection::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported Content-Type: expected application/vnd.ai6.guatiao, application/json, \
                 application/yaml or application/toml",
            )
        })?;
    let value = match format {
        Format::Guatiao => guatiao::value::wire::decode(bytes)
            .map_err(|error| InputRejection::new(StatusCode::BAD_REQUEST, error.to_string()))?,
        Format::Json | Format::Yaml | Format::Toml => {
            let text = std::str::from_utf8(bytes).map_err(|_| {
                InputRejection::new(StatusCode::BAD_REQUEST, "request body must be UTF-8")
            })?;
            let how = Presentation::new();
            let parsed = match format {
                Format::Json => guatiao_serde::text::json::from_str(text, Alloc::rust(), how),
                Format::Yaml => guatiao_serde::text::yaml::from_str(text, Alloc::rust(), how),
                Format::Toml => guatiao_serde::text::toml::from_str(text, Alloc::rust(), how),
                _ => unreachable!(),
            };
            parsed
                .map_err(|error| InputRejection::new(StatusCode::BAD_REQUEST, error.to_string()))?
        }
        Format::Markdown => unreachable!(),
    };
    T::from_value(&value)
        .map_err(|error| InputRejection::new(StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))
}

/// Request body extractor reading guatiao wire, JSON, YAML or TOML by `Content-Type`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Input<T>(pub(crate) T);

impl<S, T> FromRequest<S> for Input<T>
where
    S: Send + Sync,
    T: FromValue + Schema,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let content_type = req
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        if content_type
            .as_deref()
            .and_then(Format::from_content_type)
            .is_none()
        {
            return Err(InputRejection::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported Content-Type: expected application/vnd.ai6.guatiao, application/json, \
                 application/yaml or application/toml",
            )
            .into_response());
        }
        let bytes = Bytes::from_request(req, state)
            .await
            .map_err(IntoResponse::into_response)?;
        decode_input(content_type.as_deref(), &bytes)
            .map(Self)
            .map_err(IntoResponse::into_response)
    }
}

impl<S, T> OptionalFromRequest<S> for Input<T>
where
    S: Send + Sync,
    T: FromValue + Schema,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Option<Self>, Self::Rejection> {
        let content_type = req
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        if content_type.is_none() {
            let bytes = Bytes::from_request(req, state)
                .await
                .map_err(IntoResponse::into_response)?;
            if bytes.is_empty() {
                return Ok(None);
            }
            return Err(InputRejection::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "missing Content-Type",
            )
            .into_response());
        }
        <Self as FromRequest<S>>::from_request(req, state)
            .await
            .map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use guatiao::{FromValue, Schema, ToValue};

    #[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
    #[map(deny_unknown_fields)]
    struct Sample {
        name: String,
        count: u32,
        note: Option<String>,
    }

    fn headers_with(accept: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(value) = accept {
            headers.insert(ACCEPT, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    #[test]
    fn accept_defaults_to_json_and_picks_named_formats() {
        assert_eq!(
            negotiate(&headers_with(None), &Format::DATA),
            [Format::Json]
        );
        assert_eq!(
            negotiate(&headers_with(Some("*/*")), &Format::DATA)[0],
            Format::Json
        );
        assert_eq!(
            negotiate(&headers_with(Some("application/*")), &Format::DATA)[0],
            Format::Json
        );
        assert_eq!(
            negotiate(&headers_with(Some(GUATIAO_MEDIA_TYPE)), &Format::DATA),
            [Format::Guatiao]
        );
        assert_eq!(
            negotiate(&headers_with(Some(YAML_MEDIA_TYPE)), &Format::DATA),
            [Format::Yaml]
        );
        assert_eq!(
            negotiate(&headers_with(Some(TOML_MEDIA_TYPE)), &Format::DATA),
            [Format::Toml]
        );
        assert!(negotiate(&headers_with(Some("application/xml")), &Format::DATA).is_empty());
        assert!(negotiate(&headers_with(Some("application/json;q=0")), &Format::DATA).is_empty());
    }

    #[test]
    fn accept_honors_q_values_specificity_and_markdown_preference() {
        assert_eq!(
            negotiate(
                &headers_with(Some("application/yaml;q=0.5, application/toml;q=0.9")),
                &Format::DATA
            ),
            [Format::Toml, Format::Yaml]
        );
        assert_eq!(
            negotiate(
                &headers_with(Some("text/markdown, application/json")),
                &Format::DOCUMENT
            )[0],
            Format::Markdown
        );
        assert_eq!(
            negotiate(
                &headers_with(Some("application/json, text/markdown")),
                &Format::DOCUMENT
            )[0],
            Format::Json
        );
        assert_eq!(
            negotiate(&headers_with(Some("*/*")), &Format::DOCUMENT)[0],
            Format::Json
        );
        assert_eq!(
            negotiate(
                &headers_with(Some("text/markdown, */*;q=0.8")),
                &Format::DOCUMENT
            )[0],
            Format::Markdown
        );
    }

    #[test]
    fn input_decodes_all_four_formats_and_distinguishes_syntax_from_schema_errors() {
        let item = Sample {
            name: "alpha".to_owned(),
            count: 3,
            note: Some("ok".to_owned()),
        };
        let val = item.to_value().unwrap();

        let wire = guatiao::value::wire::to_bytes(&val).unwrap();
        assert_eq!(
            decode_input::<Sample>(Some(GUATIAO_MEDIA_TYPE), &wire).unwrap(),
            item
        );

        let json = guatiao_serde::text::json::to_string(&val, Presentation::new()).unwrap();
        assert_eq!(
            decode_input::<Sample>(Some("application/json; charset=utf-8"), json.as_bytes())
                .unwrap(),
            item
        );

        let yaml = guatiao_serde::text::yaml::to_string(&val, Presentation::new()).unwrap();
        assert_eq!(
            decode_input::<Sample>(Some(YAML_MEDIA_TYPE), yaml.as_bytes()).unwrap(),
            item
        );

        let toml = guatiao_serde::text::toml::to_string(&val, Presentation::new()).unwrap();
        assert_eq!(
            decode_input::<Sample>(Some(TOML_MEDIA_TYPE), toml.as_bytes()).unwrap(),
            item
        );

        assert_eq!(
            decode_input::<Sample>(None, b"{}").unwrap_err().status,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            decode_input::<Sample>(Some("text/plain"), b"{}")
                .unwrap_err()
                .status,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            decode_input::<Sample>(Some(JSON_MEDIA_TYPE), b"{bad")
                .unwrap_err()
                .status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            decode_input::<Sample>(Some(JSON_MEDIA_TYPE), br#"{"name":"x","count":"bad"}"#)
                .unwrap_err()
                .status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            decode_input::<Sample>(
                Some(JSON_MEDIA_TYPE),
                br#"{"name":"x","count":1,"extra":true}"#
            )
            .unwrap_err()
            .status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    #[tokio::test]
    async fn toml_falls_back_or_refuses_when_value_is_not_a_table() {
        let list = vec!["a".to_owned(), "b".to_owned()];
        let refused = answer(&headers_with(Some(TOML_MEDIA_TYPE)), &list);
        assert_eq!(refused.status(), StatusCode::NOT_ACCEPTABLE);

        let fallback = answer(
            &headers_with(Some("application/toml, application/json;q=0.5")),
            &list,
        );
        assert_eq!(fallback.status(), StatusCode::OK);
        assert_eq!(fallback.headers()[CONTENT_TYPE], JSON_MEDIA_TYPE);
    }
}
