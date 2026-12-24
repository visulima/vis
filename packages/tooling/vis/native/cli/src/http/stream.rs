//! The two requests `vis advisories sync` makes in place of a Node `fetch`: a HEAD that reads the ETag of a dump, and a GET
//! that is streamed to a file, because the dump of an ecosystem is hundreds of megabytes and [`HttpClient::get`] keeps a
//! body in memory under a cap.
//!
//! Both leave to the caller what `fetch` would decide differently, by reporting it as an error the caller hands to Node:
//! a redirect is not followed (`fetch` follows a different set of them), a status other than 200 for the GET is an error, and
//! so is a body in an encoding this client does not decode. The limits are undici's: ten seconds to connect and no byte for
//! five minutes ends a request, however long the body is in all.

// Only the unix build of `vis advisories sync` makes these requests.
#![cfg_attr(not(unix), allow(dead_code))]

use std::io::{self, Write};
use std::time::Duration;

use ureq::http::Response;
use ureq::Body;

use super::{host_of, HttpClient, HttpError};

/// How long a connection may take (undici's `connect.timeout`).
const CONNECT_LIMIT: Duration = Duration::from_secs(10);

/// How long the server may stay silent before the request ends (undici's `headersTimeout` and `bodyTimeout`).
const IDLE_LIMIT: Duration = Duration::from_secs(300);

/// The answer to a HEAD request.
#[derive(Debug)]
pub(crate) struct Head {
    pub(crate) status: u16,
    /// The values of every `etag` header, in the order they arrived: `fetch` joins several with a comma.
    pub(crate) etags: Vec<String>,
}

impl Head {
    /// Whether the status is in the 2xx range (`Response.ok`).
    pub(crate) fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

impl HttpClient {
    /// A HEAD request. Any status is an answer; a redirect, a refused connection and the like are errors.
    pub(crate) fn head(&self, url: &str, headers: &[(&str, &str)]) -> Result<Head, HttpError> {
        let mut request = self
            .agent()
            .head(url)
            .config()
            .timeout_global(None)
            .timeout_connect(Some(CONNECT_LIMIT))
            .timeout_per_read(Some(IDLE_LIMIT))
            .build();

        for (name, value) in headers {
            request = request.header(*name, *value);
        }

        let response = request.call().map_err(|error| HttpError::from_ureq(error, host_of(url)))?;
        let status = response.status().as_u16();

        refuse_redirect(&response, status)?;

        Ok(Head { status, etags: header_values(&response, "etag")? })
    }

    /// A GET whose 200 answer is copied to `sink` as it arrives, with no limit on its size. Returns the `etag` header values.
    /// Anything but a 200 (a `fetch` response with a body is `ok` for every 2xx, but a 204 has none) is an error, and so is
    /// a redirect.
    pub(crate) fn download(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        sink: &mut dyn Write,
    ) -> Result<Vec<String>, HttpError> {
        let mut request = self
            .agent()
            .get(url)
            .config()
            .timeout_global(None)
            .timeout_connect(Some(CONNECT_LIMIT))
            .timeout_per_read(Some(IDLE_LIMIT))
            .build();

        for (name, value) in headers {
            request = request.header(*name, *value);
        }

        let mut response = request.call().map_err(|error| HttpError::from_ureq(error, host_of(url)))?;
        let status = response.status().as_u16();

        refuse_redirect(&response, status)?;

        if status != 200 {
            return Err(HttpError::Status { code: status, body: String::new() });
        }

        // The agent strips `content-encoding` from a body it has decoded (it decodes exactly `gzip`), so any encoding still named
        // here is one that was not decoded, `x-gzip` and a second header included: the body would be written as it came.
        let encodings = header_values(&response, "content-encoding")?;

        if !encodings.iter().all(|value| value.trim().eq_ignore_ascii_case("identity")) {
            return Err(HttpError::Decode(format!("content-encoding {} is not decoded here", encodings.join(", "))));
        }

        let etags = header_values(&response, "etag")?;
        let mut body = response.body_mut().with_config().limit(u64::MAX).reader();

        io::copy(&mut body, sink).map_err(|error| HttpError::Request(error.to_string()))?;

        Ok(etags)
    }
}

/// A redirect with a `location` is not followed: `fetch` follows more of them than this client does.
fn refuse_redirect(response: &Response<Body>, status: u16) -> Result<(), HttpError> {
    if matches!(status, 301 | 302 | 303 | 307 | 308) && response.headers().contains_key("location") {
        return Err(HttpError::Redirect(status));
    }

    Ok(())
}

/// Every value of the header `name`; a value that is not visible ASCII is an error (`fetch` reads it as Latin-1).
fn header_values(response: &Response<Body>, name: &str) -> Result<Vec<String>, HttpError> {
    response
        .headers()
        .get_all(name)
        .iter()
        .map(|value| {
            value
                .to_str()
                .map(str::to_owned)
                .map_err(|_| HttpError::Decode(format!("the {name} header is not visible ASCII")))
        })
        .collect()
}
