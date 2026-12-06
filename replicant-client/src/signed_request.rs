//! Signs HTTP requests to the host's web API with the stored credential. A build without sockets
//! only signs; the host sends the request itself.

use std::collections::BTreeMap;

#[cfg(not(target_os = "wasi"))]
use crate::enrollment::{self, EnrollError};
use crate::transport::wire::JoinAuth;

/// Whether the request line can be signed: an upper-case method and a path (with any query)
/// starting with `/` that is already percent-encoded and normalized, so the server receives
/// exactly the signed text.
pub fn is_valid_request(method: &str, path_with_query: &str) -> bool {
    !method.is_empty()
        && method.bytes().all(|byte| byte.is_ascii_uppercase())
        && path_with_query.starts_with('/')
        && url::Url::parse(&format!("https://x{path_with_query}")).is_ok_and(|url| {
            let query = url.query().map(|query| format!("?{query}"));
            format!("{}{}", url.path(), query.unwrap_or_default()) == path_with_query
        })
}

/// The four `x-replicant-*` headers. The signed body is
/// `"{method}\n{path_with_query}\n{body}"`, with `body` empty when the request has none.
pub fn headers(
    auth: &JoinAuth,
    timestamp: i64,
    method: &str,
    path_with_query: &str,
    body: &str,
) -> BTreeMap<&'static str, String> {
    let signed = format!("{method}\n{path_with_query}\n{body}");
    BTreeMap::from([
        ("x-replicant-api-key", auth.api_key.clone()),
        ("x-replicant-timestamp", timestamp.to_string()),
        ("x-replicant-email", auth.email.clone()),
        ("x-replicant-signature", auth.signature(timestamp, &signed)),
    ])
}

#[cfg(not(target_os = "wasi"))]
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

/// `base_url` as `scheme://host[:port]`, so the path the server receives is the signed one.
#[cfg(not(target_os = "wasi"))]
fn origin(base_url: &str) -> Result<String, EnrollError> {
    enrollment::validate_url(base_url)?;
    let url = url::Url::parse(base_url).map_err(|_| EnrollError::InsecureUrl)?;
    if !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(EnrollError::NotAnOrigin);
    }
    Ok(url.origin().ascii_serialization())
}

/// Sends one signed request to `base_url`, an origin validated as enrollment does, and returns
/// any status with its body. A non-empty `body` is sent as `application/json`. Never follows
/// redirects.
#[cfg(not(target_os = "wasi"))]
pub async fn send(
    base_url: &str,
    auth: &JoinAuth,
    method: &str,
    path_with_query: &str,
    body: &str,
) -> Result<Response, EnrollError> {
    let origin = origin(base_url)?;
    let method = reqwest::Method::from_bytes(method.as_bytes())
        .map_err(|error| EnrollError::Http(error.to_string()))?;
    let url = format!("{origin}{path_with_query}");
    let headers = headers(
        auth,
        crate::store::now_unix(),
        method.as_str(),
        path_with_query,
        body,
    );
    let mut request =
        enrollment::build_client(enrollment::CONNECT_TIMEOUT, enrollment::REQUEST_TIMEOUT)
            .request(method, url);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    if !body.is_empty() {
        request = request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_owned());
    }
    let response = request
        .send()
        .await
        .map_err(enrollment::map_request_error)?;
    let status = response.status().as_u16();
    let body = response
        .text()
        .await
        .map_err(enrollment::map_request_error)?;
    Ok(Response { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    fn auth() -> JoinAuth {
        JoinAuth {
            email: "a@example.com".into(),
            api_key: format!("rpa_{}", "b".repeat(64)),
            api_secret: format!("rps_{}", "a".repeat(64)),
        }
    }

    fn hmac_hex(secret: &str, message: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(message.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    #[test]
    fn headers_sign_the_method_path_and_body_as_the_server_checks_them() {
        let auth = auth();
        let headers = headers(
            &auth,
            1_700_000_000,
            "POST",
            "/api/v1/added",
            r#"{"key":"k"}"#,
        );
        let expected = hmac_hex(
            &auth.api_secret,
            &format!(
                "1700000000.a@example.com.{}.POST\n/api/v1/added\n{{\"key\":\"k\"}}",
                auth.api_key
            ),
        );
        assert_eq!(
            headers,
            BTreeMap::from([
                ("x-replicant-api-key", auth.api_key.clone()),
                ("x-replicant-timestamp", "1700000000".to_string()),
                ("x-replicant-email", "a@example.com".to_string()),
                ("x-replicant-signature", expected),
            ])
        );
    }

    #[test]
    fn an_empty_body_is_signed_as_empty() {
        let auth = auth();
        let headers = headers(&auth, 1_700_000_000, "GET", "/api/v1/added?page=2", "");
        let expected = hmac_hex(
            &auth.api_secret,
            &format!(
                "1700000000.a@example.com.{}.GET\n/api/v1/added?page=2\n",
                auth.api_key
            ),
        );
        assert_eq!(headers["x-replicant-signature"], expected);
    }

    #[test]
    fn only_an_upper_case_method_and_an_absolute_path_are_signed() {
        assert!(is_valid_request("POST", "/api/v1/added?x=1"));
        assert!(!is_valid_request("post", "/api/v1/added"));
        assert!(!is_valid_request("", "/api/v1/added"));
        assert!(!is_valid_request("POST", "api/v1/added"));
        assert!(!is_valid_request("POST", "/api/v1/added\nx"));
        assert!(!is_valid_request("POST", "/a b"));
    }

    #[test]
    fn only_a_path_sent_exactly_as_given_is_signed() {
        assert!(!is_valid_request("GET", "/a/{b}"));
        assert!(!is_valid_request("GET", "/a?q=é"));
        assert!(!is_valid_request("GET", "/a?q=\"x\""));
        assert!(!is_valid_request("GET", "/a/../b"));
        assert!(!is_valid_request("GET", "/a#f"));
        assert!(!is_valid_request("GET", "/a\tb"));
        assert!(is_valid_request("GET", "/a/%7Bb%7D?q=%C3%A9"));
        assert!(is_valid_request("GET", "/"));
    }

    #[cfg(not(target_os = "wasi"))]
    mod native {
        use super::*;
        use wiremock::matchers::{body_string, header, method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        #[tokio::test]
        async fn send_delivers_the_signed_headers_and_body_and_returns_any_status() {
            let auth = auth();
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/api/v1/added"))
                .and(query_param("x", "1"))
                .and(header("x-replicant-api-key", auth.api_key.as_str()))
                .and(header("x-replicant-email", "a@example.com"))
                .and(header("content-type", "application/json"))
                .and(body_string(r#"{"key":"k"}"#))
                .respond_with(ResponseTemplate::new(409).set_body_string(r#"{"error":"exists"}"#))
                .expect(1)
                .mount(&server)
                .await;

            let response = send(
                &server.uri(),
                &auth,
                "POST",
                "/api/v1/added?x=1",
                r#"{"key":"k"}"#,
            )
            .await
            .unwrap();
            assert_eq!(response.status, 409);
            assert_eq!(response.body, r#"{"error":"exists"}"#);

            let received = &server.received_requests().await.unwrap()[0];
            let value = |name: &str| received.headers[name].to_str().unwrap().to_string();
            let timestamp: i64 = value("x-replicant-timestamp").parse().unwrap();
            assert!((timestamp - crate::store::now_unix()).abs() < 60);
            assert_eq!(
                value("x-replicant-signature"),
                headers(
                    &auth,
                    timestamp,
                    "POST",
                    "/api/v1/added?x=1",
                    r#"{"key":"k"}"#
                )["x-replicant-signature"]
            );
            server.verify().await;
        }

        #[tokio::test]
        async fn send_without_a_body_sends_no_content_type() {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v1/added"))
                .respond_with(ResponseTemplate::new(200).set_body_string("[]"))
                .mount(&server)
                .await;

            let response = send(
                &format!("{}/", server.uri()),
                &auth(),
                "GET",
                "/api/v1/added",
                "",
            )
            .await
            .unwrap();
            assert_eq!((response.status, response.body.as_str()), (200, "[]"));
            let received = &server.received_requests().await.unwrap()[0];
            assert!(received.headers.get("content-type").is_none());
            assert!(received.body.is_empty());
        }

        #[tokio::test]
        async fn send_refuses_a_base_url_that_is_not_an_origin() {
            let server = MockServer::start().await;
            let uri = server.uri();
            for base_url in [
                format!("{uri}/app"),
                format!("{uri}/app/"),
                format!("{uri}//"),
                format!("{uri}?q=1"),
                format!("{uri}/?"),
                format!("{uri}/#f"),
                uri.replace("://", "://user@"),
                uri.replace("://", "://:pw@"),
            ] {
                assert!(
                    matches!(
                        send(&base_url, &auth(), "GET", "/api/v1/added", "").await,
                        Err(EnrollError::NotAnOrigin)
                    ),
                    "{base_url}"
                );
            }
            assert!(server.received_requests().await.unwrap().is_empty());
        }

        #[test]
        fn the_origin_drops_a_trailing_slash() {
            assert_eq!(
                origin("https://example.com/").unwrap(),
                "https://example.com"
            );
            assert_eq!(
                origin("http://127.0.0.1:8080").unwrap(),
                "http://127.0.0.1:8080"
            );
        }

        #[tokio::test]
        async fn send_refuses_plain_http_off_localhost() {
            assert!(matches!(
                send("http://example.com", &auth(), "GET", "/", "").await,
                Err(EnrollError::InsecureUrl)
            ));
        }
    }
}
