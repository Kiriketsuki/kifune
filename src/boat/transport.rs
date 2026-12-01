//! The HTTP seam under `HttpBoat`. Unit tests replace `UreqTransport` with a
//! fake, so no unit test needs the network.

use std::time::Duration;

use crate::error::{Error, Result, redact};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// A sync exec can run for 600 s, so one call gets 600 s plus a margin.
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(660);

/// The largest response body kifune reads. Exec output can be large.
const BODY_LIMIT: u64 = 64 * 1024 * 1024;

/// One outgoing request. It has no `Debug` derive, because the headers hold
/// the bearer key and an exec body can hold a GitHub token.
pub(crate) struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// A shorter whole-call timeout for this request. `None` keeps the
    /// agent timeout of 660 s.
    pub timeout: Option<Duration>,
}

impl HttpRequest {
    /// Returns the first header named `name`. The match ignores case.
    #[cfg(test)]
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

/// One HTTP response with any status. A non-2xx status is not an error here.
pub(crate) struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResponse {
    /// Returns the first header named `name`. The match ignores case.
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Sends one request. An `Err` means that no HTTP response came back.
pub(crate) trait Transport: Send + Sync {
    fn send(&self, req: HttpRequest) -> Result<HttpResponse>;
}

/// The live transport. One agent keeps the connection pool for every call.
pub(crate) struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new() -> Self {
        // kifune reads the boat error envelope itself, so a 4xx or 5xx status
        // must come back as a response and not as a ureq error.
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(GLOBAL_TIMEOUT))
            .build();
        UreqTransport {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Transport for UreqTransport {
    fn send(&self, req: HttpRequest) -> Result<HttpResponse> {
        let mut builder = ureq::http::Request::builder()
            .method(req.method)
            .uri(&req.url);
        for (name, value) in &req.headers {
            builder = builder.header(name, value);
        }
        // A GET or DELETE sends no body at all, not an empty one.
        let timeout = req.timeout;
        let sent = match req.body {
            Some(body) => builder.body(body).map(|r| self.run(r, timeout)),
            None => builder.body(()).map(|r| self.run(r, timeout)),
        };
        let mut resp = sent
            .map_err(|e| transport_error(&e))?
            .map_err(|e| transport_error(&e))?;
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let body = resp
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .read_to_string()
            .map_err(|e| transport_error(&e))?;
        Ok(HttpResponse {
            status: resp.status().as_u16(),
            headers,
            body,
        })
    }
}

impl UreqTransport {
    /// Runs one request. A request timeout replaces the agent timeout.
    fn run<S: ureq::AsSendBody>(
        &self,
        req: ureq::http::Request<S>,
        timeout: Option<Duration>,
    ) -> std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        match timeout {
            Some(t) => {
                let req = self
                    .agent
                    .configure_request(req)
                    .timeout_global(Some(t))
                    .build();
                self.agent.run(req)
            }
            None => self.agent.run(req),
        }
    }
}

fn transport_error(e: &dyn std::fmt::Display) -> Error {
    Error::Http(redact(&format!("boat request failed: {e}")))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// Serves one canned reply on a loopback port and returns the request
    /// head that the client sent.
    fn serve_once(reply: &'static str) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            stream.write_all(reply.as_bytes()).unwrap();
            head
        });
        (format!("http://{addr}/api/v1/sandboxes"), handle)
    }

    /// A 429 must come back as a response with its headers and body, and not
    /// as a ureq error, or the retry policy never sees `Retry-After`.
    #[test]
    fn error_status_comes_back_as_a_response() {
        let body = r#"{"ok":false,"code":"rate_limited"}"#;
        let reply: &'static str = Box::leak(
            format!(
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\n\
                 Content-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            )
            .into_boxed_str(),
        );
        let (url, server) = serve_once(reply);
        let req = HttpRequest {
            method: "GET",
            url,
            headers: vec![("Authorization".into(), "Bearer test-only".into())],
            body: None,
            timeout: None,
        };
        let resp = UreqTransport::new().send(req).unwrap();
        assert_eq!(resp.status, 429);
        assert_eq!(resp.header("retry-after"), Some("7"));
        assert_eq!(resp.body, body);
        let head = server.join().unwrap().to_ascii_lowercase();
        assert!(head.starts_with("get /api/v1/sandboxes "), "{head}");
        assert!(head.contains("authorization: bearer test-only"), "{head}");
    }

    #[test]
    fn refused_connection_is_a_transport_error() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let req = HttpRequest {
            method: "GET",
            url: format!("http://127.0.0.1:{port}/x"),
            headers: Vec::new(),
            body: None,
            timeout: Some(Duration::from_secs(5)),
        };
        let err = UreqTransport::new().send(req).err().unwrap();
        assert!(matches!(err, Error::Http(_)));
    }
}
