//! Minimal HTTP abstraction so discovery and download logic can be tested
//! without the network. The production implementation uses `ureq` with the
//! operating system's certificate store (works behind corporate TLS proxies
//! whose CA is installed system-wide) and honours `HTTPS_PROXY`.

use crate::error::{UpdaterError, UpdaterResult};
use std::io::{Read, Write};
use std::time::Duration;

/// Upper bound for metadata responses (release list, manifests).
pub const MAX_METADATA_BYTES: u64 = 8 * 1024 * 1024;

pub trait HttpClient: Send + Sync {
    /// GET a small resource fully into memory.
    fn get_bytes(&self, url: &str, accept: &str) -> UpdaterResult<Vec<u8>>;

    /// Stream a resource into `sink`, calling `progress(done, total)`.
    /// Returning `false` from `progress` cancels the download.
    fn download(
        &self,
        url: &str,
        sink: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    ) -> UpdaterResult<u64>;
}

pub struct UreqClient {
    agent: ureq::Agent,
}

impl Default for UreqClient {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqClient {
    pub fn new() -> Self {
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_body(Some(Duration::from_secs(120)))
            .user_agent(format!(
                "handu-data-studio-updater/{}",
                hds_core::APP_VERSION
            ))
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }

    fn get(&self, url: &str, accept: &str) -> UpdaterResult<ureq::http::Response<ureq::Body>> {
        let resp = self
            .agent
            .get(url)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .call()
            .map_err(|e| UpdaterError::Http(e.to_string()))?;
        let status = resp.status().as_u16();
        if status == 403 || status == 429 {
            let remaining = header(&resp, "x-ratelimit-remaining");
            if status == 429 || remaining.as_deref() == Some("0") {
                let reset_at = header(&resp, "x-ratelimit-reset")
                    .and_then(|s| s.parse::<i64>().ok())
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                    .map(|t| t.to_rfc3339())
                    .unwrap_or_else(|| "a short wait".to_string());
                return Err(UpdaterError::RateLimited { reset_at });
            }
        }
        if !(200..300).contains(&status) {
            return Err(UpdaterError::HttpStatus {
                status,
                url: url.to_string(),
            });
        }
        Ok(resp)
    }
}

fn header(resp: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

impl HttpClient for UreqClient {
    fn get_bytes(&self, url: &str, accept: &str) -> UpdaterResult<Vec<u8>> {
        let mut resp = self.get(url, accept)?;
        resp.body_mut()
            .with_config()
            .limit(MAX_METADATA_BYTES)
            .read_to_vec()
            .map_err(|e| UpdaterError::Http(e.to_string()))
    }

    fn download(
        &self,
        url: &str,
        sink: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    ) -> UpdaterResult<u64> {
        let mut resp = self.get(url, "application/octet-stream")?;
        let total = header(&resp, "content-length").and_then(|s| s.parse().ok());
        let mut reader = resp
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024 * 1024)
            .reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| UpdaterError::Http(e.to_string()))?;
            if n == 0 {
                break;
            }
            sink.write_all(&buf[..n])
                .map_err(|e| UpdaterError::io("download", e))?;
            done += n as u64;
            if !progress(done, total) {
                return Err(UpdaterError::Http("download cancelled".into()));
            }
        }
        Ok(done)
    }
}
