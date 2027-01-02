//! Calls a route's handler in process, with typed values and no router.
//!
//! Moneypenny's tools and her confirmed proposals act on the gateway's own routes as the person.
//! They name a route by method and path; this module finds the handler that serves it in a
//! table built once for the process ([`table`]) and calls it as a function: the path's
//! parameters, its query and the body are read into the types the handler's own extractors name
//! (`Path`, `Query`, `Json`), and the person's bearer rides in the `Authorization` header the
//! handler reads, so every handler checks the person's sign-in, scope and role exactly as it does
//! for a request that came over HTTP. Nothing builds a [`axum::Router`], and nothing is parsed
//! from bytes but the answer.
//!
//! The table holds the routes a tool or a proposal can reach (every `Tool` and `Propose` route of
//! the coverage table, and the page routes a confirmed proposal reaches); a route outside it
//! answers `404`, and a test holds the table to the coverage table, so a tool cannot name a route
//! this module cannot call.

use std::future::Future;
use std::sync::{Arc, OnceLock};

use ai6::wire::OpaqueJson;
use axum::Json;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use futures_util::future::BoxFuture;
use guatiao::{FromValue, Schema};
use serde::de::DeserializeOwned;

use crate::queued::QueuedThrough;
use crate::{ApiError, Gateway};

mod table;

/// What one in-process call carries to the handler's extractors.
pub(crate) struct Context {
    gateway: Gateway,
    headers: HeaderMap,
    /// The values of the template's `{name}` segments, in order, percent-decoded.
    params: Vec<String>,
    query: Option<String>,
    body: Option<OpaqueJson>,
    through: Option<QueuedThrough>,
}

/// An extractor a handler may name, read from the call.
pub(crate) trait Supply: Sized {
    fn supply(context: &Context) -> Result<Self, Box<Response>>;
}

impl Supply for State<Gateway> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        Ok(State(context.gateway.clone()))
    }
}

impl Supply for HeaderMap {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        Ok(context.headers.clone())
    }
}

/// A handler's `Path` type: the segment values of the template, read in order.
pub(crate) trait Params: Sized {
    fn take(values: &[String]) -> Option<Self>;
}

impl Params for String {
    fn take(values: &[String]) -> Option<Self> {
        match values {
            [one] => Some(one.clone()),
            _ => None,
        }
    }
}

impl Params for (String, String) {
    fn take(values: &[String]) -> Option<Self> {
        match values {
            [a, b] => Some((a.clone(), b.clone())),
            _ => None,
        }
    }
}

impl Params for (String, String, String) {
    fn take(values: &[String]) -> Option<Self> {
        match values {
            [a, b, c] => Some((a.clone(), b.clone(), c.clone())),
            _ => None,
        }
    }
}

impl Params for (String, String, String, String) {
    fn take(values: &[String]) -> Option<Self> {
        match values {
            [a, b, c, d] => Some((a.clone(), b.clone(), c.clone(), d.clone())),
            _ => None,
        }
    }
}

impl Params for (String, u64) {
    fn take(values: &[String]) -> Option<Self> {
        match values {
            [a, b] => Some((a.clone(), b.parse().ok()?)),
            _ => None,
        }
    }
}

impl<T: Params> Supply for Path<T> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        T::take(&context.params)
            .map(Path)
            .ok_or_else(|| Box::new(ApiError::bad_request().into_response()))
    }
}

impl<T: DeserializeOwned> Supply for Query<T> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        let uri: Uri = format!("/?{}", context.query.as_deref().unwrap_or_default())
            .parse()
            .map_err(|_| Box::new(ApiError::bad_request().into_response()))?;
        Query::try_from_uri(&uri).map_err(|error| Box::new(error.into_response()))
    }
}

impl<T: DeserializeOwned> Supply for Json<T> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        let body = context
            .body
            .clone()
            .ok_or_else(|| Box::new(StatusCode::BAD_REQUEST.into_response()))?;
        body.decode::<T>().map(Json).map_err(|error| {
            Box::new((StatusCode::UNPROCESSABLE_ENTITY, error.to_string()).into_response())
        })
    }
}

/// A body a route may go without: none when the call has none, as for a request with no JSON
/// content type.
impl<T: DeserializeOwned> Supply for Option<Json<T>> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        match context.body {
            Some(_) => Json::<T>::supply(context).map(Some),
            None => Ok(None),
        }
    }
}

impl<T: FromValue + Schema> Supply for crate::answer::Input<T> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        let body = context
            .body
            .clone()
            .ok_or_else(|| Box::new(StatusCode::BAD_REQUEST.into_response()))?;
        let text = serde_json::to_string(&body)
            .map_err(|_| Box::new(StatusCode::BAD_REQUEST.into_response()))?;
        crate::answer::decode_input(Some(crate::answer::JSON_MEDIA_TYPE), text.as_bytes())
            .map(crate::answer::Input)
            .map_err(|rejection| Box::new(rejection.into_response()))
    }
}

impl<T: FromValue + Schema> Supply for Option<crate::answer::Input<T>> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        match context.body {
            Some(_) => crate::answer::Input::<T>::supply(context).map(Some),
            None => Ok(None),
        }
    }
}

/// The body as the bytes of its JSON, for a route that reads the text itself.
impl Supply for axum::body::Bytes {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        match &context.body {
            Some(body) => serde_json::to_vec(body)
                .map(Into::into)
                .map_err(|_| Box::new(ApiError::bad_request().into_response())),
            None => Ok(Self::new()),
        }
    }
}

/// The mark only the gateway's own request carries.
impl Supply for Option<axum::Extension<QueuedThrough>> {
    fn supply(context: &Context) -> Result<Self, Box<Response>> {
        Ok(context.through.clone().map(axum::Extension))
    }
}

/// What a socket gives a handler: nothing, in process.
impl Supply for Option<axum::Extension<ConnectInfo<std::net::SocketAddr>>> {
    fn supply(_: &Context) -> Result<Self, Box<Response>> {
        Ok(None)
    }
}

/// What a TLS connection gives a handler: nothing, in process.
impl Supply for Option<axum::Extension<crate::tls::ClientCertificates>> {
    fn supply(_: &Context) -> Result<Self, Box<Response>> {
        Ok(None)
    }
}

/// A handler this module can call: an async function whose arguments are all [`Supply`].
pub(crate) trait Direct<A>: Clone + Send + Sync + 'static {
    fn direct(self, context: Context) -> BoxFuture<'static, Response>;
}

macro_rules! direct_for {
    ($($argument:ident),*) => {
        impl<F, Fut, R, $($argument),*> Direct<($($argument,)*)> for F
        where
            F: Fn($($argument),*) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = R> + Send + 'static,
            R: IntoResponse,
            $($argument: Supply + Send + 'static),*
        {
            #[allow(non_snake_case, unused_variables)]
            fn direct(self, context: Context) -> BoxFuture<'static, Response> {
                Box::pin(async move {
                    $(
                        let $argument = match $argument::supply(&context) {
                            Ok(value) => value,
                            Err(refusal) => return *refusal,
                        };
                    )*
                    self($($argument),*).await.into_response()
                })
            }
        }
    };
}

direct_for!();
direct_for!(A1);
direct_for!(A1, A2);
direct_for!(A1, A2, A3);
direct_for!(A1, A2, A3, A4);
direct_for!(A1, A2, A3, A4, A5);
direct_for!(A1, A2, A3, A4, A5, A6);

type Call = Arc<dyn Fn(Context) -> BoxFuture<'static, Response> + Send + Sync>;

/// One route of the table: a method, a path template and the handler.
pub(crate) struct Route {
    method: Method,
    template: &'static str,
    call: Call,
}

/// A route of the table, for the handler `handler`.
fn route<A, H: Direct<A>>(method: Method, template: &'static str, handler: H) -> Route {
    Route {
        method,
        template,
        call: Arc::new(move |context| handler.clone().direct(context)),
    }
}

/// The table, built once for the process: handlers are functions and take the gateway as an
/// argument, so no gateway owns it.
fn routes() -> &'static [Route] {
    static ROUTES: OnceLock<Vec<Route>> = OnceLock::new();
    ROUTES.get_or_init(table::routes)
}

/// The `(method, template)` of every route in the table, for the test that holds it to the
/// coverage table.
#[cfg(test)]
pub(crate) fn listed() -> Vec<(Method, &'static str)> {
    routes()
        .iter()
        .map(|route| (route.method.clone(), route.template))
        .collect()
}

/// The values a request path gives a template: `None` when it does not fit; the second member
/// says, for each segment, whether the template spells it out (so the more specific template
/// wins, as it does in the router).
fn matches(template: &str, path: &str) -> Option<(Vec<String>, Vec<bool>)> {
    let mut values = Vec::new();
    let mut literal = Vec::new();
    let mut have = path.trim_start_matches('/').split('/');
    for want in template.trim_start_matches('/').split('/') {
        let got = have.next()?;
        if want.starts_with('{') && want.ends_with('}') {
            if got.is_empty() {
                return None;
            }
            values.push(percent_decoded(got)?);
            literal.push(false);
        } else if want == got {
            literal.push(true);
        } else {
            return None;
        }
    }
    have.next().is_none().then_some((values, literal))
}

/// `segment` with its `%XX` escapes read, or `None` when they are not UTF-8.
fn percent_decoded(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(pair) = bytes.get(at + 1..at + 3)
            && let Ok(text) = std::str::from_utf8(pair)
            && let Ok(byte) = u8::from_str_radix(text, 16)
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What `method` `path_and_query` answers, calling the handler in process as the person whose
/// `headers` carry their sign-in. A route the table does not hold answers `404`.
pub(crate) async fn call(
    gateway: &Gateway,
    headers: HeaderMap,
    method: &Method,
    path_and_query: &str,
    body: Option<OpaqueJson>,
    through: Option<QueuedThrough>,
) -> Response {
    let (path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, Some(query.to_owned())),
        None => (path_and_query, None),
    };
    let found = routes()
        .iter()
        .filter(|route| route.method == *method)
        .filter_map(|route| matches(route.template, path).map(|found| (route, found)))
        .max_by(|(_, (_, a)), (_, (_, b))| a.cmp(b));
    let Some((route, (params, _))) = found else {
        return ApiError::not_found().into_response();
    };
    (route.call)(Context {
        gateway: gateway.clone(),
        headers,
        params,
        query,
        body,
        through,
    })
    .await
}

#[cfg(test)]
mod tests;
