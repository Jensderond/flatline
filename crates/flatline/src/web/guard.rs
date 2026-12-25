//! Only the page of this server gets an answer. Every other website that is open in the same browser is refused.
//!
//! | An attack from another website | What stops it |
//! |---|---|
//! | its own name points at this Mac (DNS rebinding) | `Host` |
//! | `fetch`, a form, a WebSocket | `Origin`, `Sec-Fetch-Site` |
//! | an image, script or frame, which send no `Origin` | `Sec-Fetch-Site`, and the headers of the answer |
//! | changing something | there is only `GET`, and it changes nothing: the page asks over its WebSocket |

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

#[derive(Clone)]
pub struct Guard(Arc<Allowed>);

struct Allowed {
    hosts: [String; 2],
    /// On every answer, also a refusal.
    headers: Vec<(HeaderName, HeaderValue)>,
}

impl Guard {
    pub fn new(port: u16) -> Self {
        let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        // Rune adds a style sheet of its own. No other script than ours can run, and nothing goes to another address.
        let policy = format!(
            "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self'; \
             connect-src 'self' ws://{} ws://{}; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
            hosts[0], hosts[1]
        );
        let policy = HeaderValue::from_str(&policy).expect("plain text");
        let fixed = HeaderValue::from_static;
        let headers = vec![
            (header::CONTENT_SECURITY_POLICY, policy),
            (header::X_FRAME_OPTIONS, fixed("DENY")),
            (header::X_CONTENT_TYPE_OPTIONS, fixed("nosniff")),
            (header::REFERRER_POLICY, fixed("no-referrer")),
            (
                HeaderName::from_static("cross-origin-resource-policy"),
                fixed("same-origin"),
            ),
            (
                HeaderName::from_static("cross-origin-opener-policy"),
                fixed("same-origin"),
            ),
        ];
        Self(Arc::new(Allowed { hosts, headers }))
    }

    fn lets_in(&self, request: &Request) -> bool {
        let headers = request.headers();
        let Some(host) = only(headers, &header::HOST).filter(|host| self.0.hosts.iter().any(|ours| ours == host))
        else {
            return false;
        };
        // An address with a host in it goes before `Host`. No browser sends one here.
        if request.uri().authority().is_some() {
            return false;
        }
        let is_live = headers.contains_key(header::UPGRADE);
        let origin_is_ours = match only(headers, &header::ORIGIN) {
            Some(origin) => origin == format!("http://{host}"),
            // Browsers always send it with a WebSocket.
            None => !headers.contains_key(header::ORIGIN) && !is_live,
        };
        let site = HeaderName::from_static("sec-fetch-site");
        let site_is_ours = match only(headers, &site) {
            Some("same-origin" | "none") => true,
            Some(_) => is_link(headers) && !request.uri().path().starts_with("/_/"),
            // Safari before 16.4.
            None => !headers.contains_key(site),
        };
        origin_is_ours && site_is_ours
    }
}

/// A link on another website may open the page, as a tab of its own.
fn is_link(headers: &HeaderMap) -> bool {
    let says = |name, value| only(headers, &HeaderName::from_static(name)) == Some(value);
    says("sec-fetch-mode", "navigate") && says("sec-fetch-dest", "document")
}

/// The value of a header that is there exactly once.
fn only<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    values.next().filter(|_| values.next().is_none())?.to_str().ok()
}

pub async fn check(State(guard): State<Guard>, request: Request, next: Next) -> Response {
    let is_ours = guard.lets_in(&request);
    let mut response = if !is_ours {
        (
            StatusCode::FORBIDDEN,
            "Only the page of Flatline itself gets an answer here.\n",
        )
            .into_response()
    } else if request.method() != Method::GET {
        StatusCode::METHOD_NOT_ALLOWED.into_response()
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    for (name, value) in &guard.0.headers {
        headers.insert(name, value.clone());
    }
    if !is_ours {
        // Otherwise another website could keep very many of them open.
        headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response
}
