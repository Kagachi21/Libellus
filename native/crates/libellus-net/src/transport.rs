//! The opt-in HTTP transport: `curl` from the operating system, not a Cargo client.
//!
//! Compiled only with the `os-client` feature. The default build has no socket
//! code at all: it uses [`crate::provider::UnwiredTransport`], whose refusal says
//! so. This module adds no dependency and no `unsafe`; the one external process
//! is named in the refusal when it is absent, so a host without curl gets a
//! cause rather than an empty response.
//!
//! Token material never enters the command line. Headers, including the bearer
//! token, are passed to curl's `-K -` configuration on **stdin**, and the body
//! is written to a scratch file named from that config. The argv carries only
//! the URL, two scratch paths and fixed flags. Both scratch files are deleted
//! on every path, including a failed request.
//!
//! [VERIFY] The curl flags `-K -`, `-o <file>`, `-w %{http_code}` and a
//! `data-binary = @"<path>"` config line are the interface this file was
//! written against. Nothing here has been compiled or run; if a shipped curl
//! differs, the correction stays inside `CurlTransport::request`.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::provider::{transport_failed, HttpTransport, HttpResponse, NetRefusal};

/// The utility named in every refusal from this module.
pub const CURL: &str = "curl";

/// What the opt-in transport does not claim.
pub const TRANSPORT_LIMITATION: &str = "With the os-client feature, requests are sent by the curl utility the operating system provides. Libellus bundles no HTTP client and no TLS stack, and passes headers through stdin so a token never appears in a process argument list. A missing utility is named in the refusal; the default build links no socket code at all.";

static NEXT: AtomicU64 = AtomicU64::new(0);

fn scratch(label: &str) -> PathBuf {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "libellus-net-{label}-{}-{serial}",
        std::process::id()
    ))
}

fn config_quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn reason_of(output: &Output) -> String {
    for bytes in [&output.stderr, &output.stdout] {
        let text = String::from_utf8_lossy(bytes).trim().to_string();
        if !text.is_empty() {
            let first = text.lines().next().unwrap_or(&text).trim();
            return first.chars().take(180).collect();
        }
    }
    "curl reported no reason".to_string()
}

/// A transport that uses the system's curl. Exists only with `os-client`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CurlTransport;

impl HttpTransport for CurlTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<HttpResponse, NetRefusal> {
        if !matches!(method, "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
            return Err(transport_failed(
                CURL,
                format!("{method} is not one of the methods this transport allows."),
            ));
        }

        let body_file = scratch("body");
        let output_file = scratch("response");
        let result = (|| -> Result<HttpResponse, NetRefusal> {
            if let Some(bytes) = body {
                fs::write(&body_file, bytes).map_err(|error| {
                    transport_failed(CURL, format!("the request body could not be staged: {error}"))
                })?;
            }

            let mut config = format!("request = \"{}\"\n", config_quote(method));
            for (name, value) in headers {
                config.push_str(&format!(
                    "header = \"{}: {}\"\n",
                    config_quote(name),
                    config_quote(value)
                ));
            }
            if body.is_some() {
                config.push_str(&format!(
                    "data-binary = @\"{}\"\n",
                    config_quote(&body_file.to_string_lossy())
                ));
            }

            let mut child = Command::new(CURL)
                .arg("-sS")
                .arg("-K")
                .arg("-")
                .arg("-o")
                .arg(&output_file)
                .arg("-w")
                .arg("%{http_code}")
                .arg(url)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| {
                    transport_failed(CURL, format!("{CURL} could not be started: {error}"))
                })?;
            {
                let mut stdin = child.stdin.take().expect("stdin was piped");
                stdin.write_all(config.as_bytes()).map_err(|error| {
                    transport_failed(CURL, format!("the request config could not be sent: {error}"))
                })?;
            }
            let output = child.wait_with_output().map_err(|error| {
                transport_failed(CURL, format!("{CURL} stopped: {error}"))
            })?;
            if !output.status.success() {
                return Err(transport_failed(CURL, reason_of(&output)));
            }
            let status = String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<u16>()
                .map_err(|_| transport_failed(CURL, "curl reported no HTTP status."))?;
            let bytes = fs::read(&output_file).map_err(|error| {
                transport_failed(CURL, format!("the response could not be read: {error}"))
            })?;
            Ok(HttpResponse {
                status,
                body: bytes,
            })
        })();
        let _ = fs::remove_file(&body_file);
        let _ = fs::remove_file(&output_file);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curl_config_quotes_the_separator_and_the_quote() {
        assert_eq!(config_quote("a\\b"), "a\\\\b");
        assert_eq!(config_quote("a\"b"), "a\\\"b");
    }

    #[test]
    fn an_unsupported_method_is_refused_before_a_process_starts() {
        let error = CurlTransport
            .request("TRACE", "https://example.test", &[], None)
            .expect_err("refused");
        assert_eq!(error.code(), "net_transport_failed");
        assert!(error.message().contains("TRACE"));
    }

    #[test]
    fn a_scratch_name_has_no_token_material_in_it() {
        let path = scratch("body");
        let name = path.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("libellus-net-body-"));
    }
}
