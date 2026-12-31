//! Who may use the dashboard: only the browser that opened the link which
//! `odwarden dashboard` printed. A page of another website, another program on
//! this computer and a name that merely leads to this computer are refused.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use axum::extract::{Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};

use crate::policy::identity::digest;

/// The browser gets the link as an argument, which other users of the computer
/// can see. So that link works once, and only for a short time.
const ONE_TIME: Duration = Duration::from_secs(60);

pub struct Access {
    port: u16,
    token: String,
    code: Mutex<Option<(String, Instant)>>,
}

impl Access {
    pub fn new(port: u16) -> Result<Self> {
        Ok(Self {
            port,
            token: random()?,
            code: Mutex::new(None),
        })
    }

    /// The link for the terminal. It works until the dashboard ends.
    pub fn link(&self) -> String {
        format!("http://127.0.0.1:{}/?token={}", self.port, self.token)
    }

    pub fn one_time_link(&self) -> Result<String> {
        let code = random()?;
        let link = format!("http://127.0.0.1:{}/?code={code}", self.port);
        *self.code.lock().expect("no panic while locked") = Some((code, Instant::now()));
        Ok(link)
    }

    /// Cookies are shared by all ports, so the name has the port.
    fn cookie(&self) -> String {
        format!("odwarden-{}", self.port)
    }

    fn is_own_host(&self, host: &str) -> bool {
        let port = self.port;
        host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
    }

    fn check(&self, method: &Method, uri: &Uri, headers: &HeaderMap) -> Decision {
        let host = single(headers, &header::HOST);
        let is_own = |host: &str| self.is_own_host(host);
        let in_address = uri.authority().is_none_or(|host| is_own(host.as_str()));
        if !host.is_some_and(is_own) || !in_address {
            return Decision::Refuse("This address does not belong to the dashboard.");
        }
        let origin = single(headers, &header::ORIGIN);
        let is_same = origin.and_then(|origin| origin.strip_prefix("http://")) == host;
        // Browsers always say where a form comes from.
        let changes = !matches!(*method, Method::GET | Method::HEAD);
        if (headers.contains_key(header::ORIGIN) || changes) && !is_same {
            return Decision::Refuse("The request comes from another website.");
        }
        if *method == Method::GET && uri.path() == "/" {
            let query = uri.query().unwrap_or_default();
            for part in query.split('&') {
                let is_valid = match part.split_once('=') {
                    Some(("token", token)) => is_equal(token, &self.token),
                    Some(("code", code)) => self.use_code(code),
                    _ => continue,
                };
                return if is_valid {
                    Decision::LogIn
                } else {
                    Decision::Refuse(NEEDS_LINK)
                };
            }
        }
        let name = self.cookie();
        let has_token =
            cookies(headers).any(|(key, value)| key == name && is_equal(value, &self.token));
        if has_token {
            Decision::Allow
        } else {
            Decision::Refuse(NEEDS_LINK)
        }
    }

    fn use_code(&self, given: &str) -> bool {
        let mut code = self.code.lock().expect("no panic while locked");
        let is_valid = code
            .as_ref()
            .is_some_and(|(code, since)| is_equal(given, code) && since.elapsed() < ONE_TIME);
        if is_valid {
            *code = None;
        }
        is_valid
    }
}

const NEEDS_LINK: &str = "Open the link that `odwarden dashboard` printed in the terminal. An old link stops working \
     when the dashboard is started again.";

enum Decision {
    Allow,
    /// The link was right: remember it in a cookie and hide it from the address.
    LogIn,
    Refuse(&'static str),
}

pub async fn check(State(access): State<Arc<Access>>, request: Request, next: Next) -> Response {
    let mut response = match access.check(request.method(), request.uri(), request.headers()) {
        Decision::Allow => next.run(request).await,
        Decision::LogIn => {
            // `Lax`, because `Strict` would not be sent after the browser was
            // opened by another program. Changes need the right origin anyway.
            let cookie = format!(
                "{}={}; Path=/; HttpOnly; SameSite=Lax",
                access.cookie(),
                access.token
            );
            ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
        }
        Decision::Refuse(reason) => {
            (StatusCode::FORBIDDEN, format!("OdWarden: {reason}\n")).into_response()
        }
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
             connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // Not `no-referrer`: with it, browsers hide the origin of a form.
        (header::REFERRER_POLICY, "same-origin"),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
        (
            HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    // Pages hold private code, so the browser must not keep them.
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response
}

/// The value of a header that is there exactly once.
fn single<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

pub fn cookies(headers: &HeaderMap) -> impl Iterator<Item = (&str, &str)> {
    let values = headers.get_all(header::COOKIE).iter();
    values
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
}

/// Compares fingerprints, so that the time tells nothing about the token.
fn is_equal(given: &str, token: &str) -> bool {
    digest([given]) == digest([token])
}

fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no random numbers: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_one_time_link_works_once() {
        let access = Access::new(1).unwrap();
        assert!(!access.use_code(""));
        let link = access.one_time_link().unwrap();
        let code = link.split_once("code=").unwrap().1;
        assert!(!access.use_code("wrong"));
        assert!(access.use_code(code));
        assert!(!access.use_code(code));
        assert!(!link.contains(&access.token));
    }
}
