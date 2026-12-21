//! Signing in to GitHub with the OAuth device flow (RFC 8628), for Git
//! sync over HTTPS (ADR-0050).
//!
//! The person starts it. The app asks GitHub for a short code, shows it, and
//! the person enters it on GitHub's page in their own browser. Meanwhile the
//! app asks GitHub, at the interval GitHub sets, whether the code was
//! accepted. The resulting token is then stored like a pasted one. Every
//! request asks the network policy for [`NetworkPurpose::GitSync`] first.
//! The device code and the token never appear in errors or logs.

use std::time::Duration;

use hds_core::{NetworkPolicy, NetworkPurpose};
use serde::Deserialize;

use crate::error::{GitError, GitResult};
use crate::transport::Roots;

/// GitHub's address for the device flow.
pub const GITHUB: &str = "https://github.com";

/// The scope asked for: read and write access to repositories, which push
/// needs. Nothing else.
pub const SCOPE: &str = "repo";

/// What the person needs to sign in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCode {
    /// Kept by the app; used to ask whether sign-in finished.
    pub device_code: String,
    /// The code the person enters on GitHub.
    pub user_code: String,
    /// GitHub's page where it is entered.
    pub verification_uri: String,
    pub expires_in: Duration,
    /// How long to wait between two polls.
    pub interval: Duration,
}

/// Where sign-in stands after a poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// The person has not entered the code yet.
    Pending,
    /// Polling too often: wait this long from now on.
    SlowDown(Duration),
    /// Signed in. The token is to be stored at once and dropped.
    Token(String),
    /// The person declined on GitHub.
    Denied,
    /// The code expired before it was entered.
    Expired,
}

/// The device flow against one server (GitHub, or a test server).
pub struct DeviceFlow {
    base: String,
    client_id: String,
    policy: NetworkPolicy,
    agent: ureq::Agent,
}

impl DeviceFlow {
    /// `base` must be an `https://` address (GitHub's in the app).
    pub fn new(
        base: &str,
        client_id: &str,
        policy: NetworkPolicy,
        roots: Roots,
    ) -> GitResult<Self> {
        let base = base.trim().trim_end_matches('/');
        if crate::transport::url_host(base).is_none() {
            return Err(GitError::Invalid(
                "sign-in needs an https:// address".into(),
            ));
        }
        let client_id = client_id.trim();
        if client_id.is_empty()
            || client_id.len() > 100
            || !client_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        {
            return Err(GitError::Invalid(
                "this build has no GitHub sign-in configured".into(),
            ));
        }
        let roots = match roots {
            Roots::Platform => ureq::tls::RootCerts::PlatformVerifier,
            Roots::Pem(pem) => {
                let certs: Result<Vec<_>, _> = ureq::tls::parse_pem(&pem)
                    .filter_map(|item| match item {
                        Ok(ureq::tls::PemItem::Certificate(c)) => Some(Ok(c)),
                        Ok(_) => None,
                        Err(e) => Some(Err(e)),
                    })
                    .collect();
                let certs = certs.map_err(|e| GitError::Invalid(e.to_string()))?;
                ureq::tls::RootCerts::new_with_certs(&certs)
            }
        };
        let config = ureq::Agent::config_builder()
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots).build())
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(format!("handu-data-studio/{}", hds_core::APP_VERSION))
            .build();
        Ok(Self {
            base: base.to_string(),
            client_id: client_id.to_string(),
            policy,
            agent: ureq::Agent::new_with_config(config),
        })
    }

    fn post(&self, path: &str, form: &[(&str, &str)]) -> GitResult<(u16, String)> {
        self.policy
            .check(NetworkPurpose::GitSync)
            .map_err(|e| GitError::Network(e.to_string()))?;
        let url = format!("{}{path}", self.base);
        let mut resp = self
            .agent
            .post(&url)
            .header("Accept", "application/json")
            .send_form(form.iter().copied())
            .map_err(|e| GitError::Network(format!("GitHub could not be reached: {e}")))?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .map_err(|e| GitError::Network(format!("GitHub's answer could not be read: {e}")))?;
        Ok((status, body))
    }

    /// Ask for a code the person enters on GitHub.
    pub fn start(&self) -> GitResult<DeviceCode> {
        let (status, body) = self.post(
            "/login/device/code",
            &[("client_id", &self.client_id), ("scope", SCOPE)],
        )?;
        parse_code(status, &body)
    }

    /// Ask whether the person has entered the code.
    pub fn poll(&self, device_code: &str) -> GitResult<Poll> {
        let (status, body) = self.post(
            "/login/oauth/access_token",
            &[
                ("client_id", &self.client_id),
                ("device_code", device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        )?;
        parse_poll(status, &body)
    }
}

#[derive(Deserialize)]
struct CodeBody {
    device_code: Option<String>,
    user_code: Option<String>,
    verification_uri: Option<String>,
    expires_in: Option<u64>,
    interval: Option<u64>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct TokenBody {
    access_token: Option<String>,
    token_type: Option<String>,
    error: Option<String>,
    interval: Option<u64>,
}

fn refused(error: &str) -> GitError {
    // GitHub's error codes are fixed words; anything else is not echoed.
    let known = [
        "incorrect_client_credentials",
        "device_flow_disabled",
        "unsupported_grant_type",
        "incorrect_device_code",
        "unauthorized_client",
    ];
    if known.contains(&error) {
        GitError::Network(format!("GitHub refused the sign-in ({error})"))
    } else {
        GitError::Network("GitHub refused the sign-in".into())
    }
}

/// Read GitHub's answer to a code request.
pub fn parse_code(status: u16, body: &str) -> GitResult<DeviceCode> {
    let b: CodeBody = serde_json::from_str(body).map_err(|_| {
        GitError::Network(format!("GitHub answered with status {status} and no code"))
    })?;
    if let Some(e) = b.error {
        return Err(refused(&e));
    }
    let (Some(device_code), Some(user_code), Some(uri)) =
        (b.device_code, b.user_code, b.verification_uri)
    else {
        return Err(GitError::Network(format!(
            "GitHub answered with status {status} and no code"
        )));
    };
    // The page shown to the person must be GitHub's own sign-in page.
    let host = crate::transport::url_host(&uri);
    if host.as_deref() != Some("github.com") || uri.contains('@') {
        return Err(GitError::Network(
            "GitHub's answer named a page that is not on github.com".into(),
        ));
    }
    let short =
        |s: &str, max: usize| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control);
    if !short(&device_code, 200) || !short(&user_code, 20) || uri.len() > 200 {
        return Err(GitError::Network(
            "GitHub's answer was not understood".into(),
        ));
    }
    Ok(DeviceCode {
        device_code,
        user_code,
        verification_uri: uri,
        expires_in: Duration::from_secs(b.expires_in.unwrap_or(900).clamp(60, 3600)),
        interval: Duration::from_secs(b.interval.unwrap_or(5).clamp(1, 60)),
    })
}

/// Read GitHub's answer to a poll.
pub fn parse_poll(status: u16, body: &str) -> GitResult<Poll> {
    let b: TokenBody = serde_json::from_str(body)
        .map_err(|_| GitError::Network(format!("GitHub answered with status {status}")))?;
    if let Some(token) = b.access_token {
        if b.token_type
            .as_deref()
            .is_some_and(|t| !t.eq_ignore_ascii_case("bearer"))
        {
            return Err(GitError::Network(
                "GitHub returned an unexpected kind of token".into(),
            ));
        }
        if token.is_empty() || token.len() > 1000 || !token.chars().all(|c| c.is_ascii_graphic()) {
            return Err(GitError::Network(
                "GitHub returned a token that is not valid".into(),
            ));
        }
        return Ok(Poll::Token(token));
    }
    match b.error.as_deref() {
        Some("authorization_pending") => Ok(Poll::Pending),
        Some("slow_down") => Ok(Poll::SlowDown(Duration::from_secs(
            b.interval.unwrap_or(10).clamp(1, 120),
        ))),
        Some("access_denied") => Ok(Poll::Denied),
        Some("expired_token") => Ok(Poll::Expired),
        Some(e) => Err(refused(e)),
        None => Err(GitError::Network(format!(
            "GitHub answered with status {status}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_answers_are_checked() {
        let ok = r#"{"device_code":"dc1","user_code":"WDJB-MJHT","verification_uri":"https://github.com/login/device","expires_in":899,"interval":5}"#;
        let c = parse_code(200, ok).expect("code");
        assert_eq!(c.user_code, "WDJB-MJHT");
        assert_eq!(c.interval, Duration::from_secs(5));
        for bad in [
            r#"{"device_code":"dc","user_code":"X","verification_uri":"https://evil.example/login"}"#,
            r#"{"device_code":"dc","user_code":"X","verification_uri":"http://github.com/login/device"}"#,
            r#"{"device_code":"dc","user_code":"X","verification_uri":"https://x@github.com/login"}"#,
            r#"{"device_code":"dc","user_code":"X"}"#,
            "<html>",
        ] {
            assert!(
                matches!(parse_code(200, bad), Err(GitError::Network(_))),
                "{bad}"
            );
        }
        let e = parse_code(400, r#"{"error":"device_flow_disabled"}"#).expect_err("off");
        assert!(e.to_string().contains("device_flow_disabled"), "{e}");
        let e = parse_code(400, r#"{"error":"<script>"}"#).expect_err("odd");
        assert!(!e.to_string().contains("script"), "{e}");
    }

    #[test]
    fn poll_answers_are_read() {
        assert_eq!(
            parse_poll(200, r#"{"error":"authorization_pending"}"#).expect("p"),
            Poll::Pending
        );
        assert_eq!(
            parse_poll(200, r#"{"error":"slow_down","interval":10}"#).expect("s"),
            Poll::SlowDown(Duration::from_secs(10))
        );
        assert_eq!(
            parse_poll(200, r#"{"error":"access_denied"}"#).expect("d"),
            Poll::Denied
        );
        assert_eq!(
            parse_poll(200, r#"{"error":"expired_token"}"#).expect("e"),
            Poll::Expired
        );
        assert_eq!(
            parse_poll(
                200,
                r#"{"access_token":"gho_abc","token_type":"bearer","scope":"repo"}"#
            )
            .expect("t"),
            Poll::Token("gho_abc".into())
        );
        for bad in [
            r#"{"access_token":"gho abc","token_type":"bearer"}"#,
            r#"{"access_token":"","token_type":"bearer"}"#,
            r#"{"access_token":"gho_abc","token_type":"mac"}"#,
            r#"{}"#,
        ] {
            let e = parse_poll(200, bad).expect_err(bad);
            assert!(!e.to_string().contains("gho"), "never echoes a token: {e}");
        }
    }

    #[test]
    fn only_https_and_a_configured_client() {
        let p = NetworkPolicy::new(Default::default());
        assert!(
            DeviceFlow::new("http://github.com", "Iv1.abc", p.clone(), Roots::Platform).is_err()
        );
        let e = DeviceFlow::new(GITHUB, "", p.clone(), Roots::Platform)
            .err()
            .expect("no client");
        assert!(
            e.to_string().contains("no GitHub sign-in configured"),
            "{e}"
        );
        assert!(DeviceFlow::new(GITHUB, "a b", p.clone(), Roots::Platform).is_err());
        assert!(DeviceFlow::new(GITHUB, "Iv1.abc", p, Roots::Platform).is_ok());
    }

    #[test]
    fn offline_mode_stops_sign_in_before_any_request() {
        let p = NetworkPolicy::new(hds_core::network::NetworkSettings {
            offline_mode: true,
            ..Default::default()
        });
        // An address nothing answers on: the policy refuses before trying it.
        let f = DeviceFlow::new("https://192.0.2.1", "Iv1.abc", p, Roots::Platform).expect("flow");
        let e = f.start().expect_err("offline");
        assert!(e.to_string().contains("offline mode"), "{e}");
        let e = f.poll("dc").expect_err("offline");
        assert!(e.to_string().contains("offline mode"), "{e}");
    }
}
