//! Git's smart HTTP protocol over the app's own HTTPS client.
//!
//! libgit2 is built without a TLS library. Its `https` transport is replaced
//! by this one, which uses `ureq` with rustls and the platform's certificate
//! verifier (like the updater). Each request first asks the network policy
//! for [`NetworkPurpose::GitSync`], and a request is only possible while a
//! sync the person started is in progress ([`with_sync`]); any other use
//! fails. Plain `http://` remotes are refused. The token, if any, is added as
//! a header here and never handed to libgit2.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::sync::Once;
use std::time::Duration;

use base64::Engine as _;
use git2::transport::{Service, SmartSubtransport, SmartSubtransportStream, Transport};
use hds_core::{NetworkPolicy, NetworkPurpose};

/// Which certificates the transport trusts.
#[derive(Clone)]
pub enum Roots {
    /// The operating system's trust store (always, in the app).
    Platform,
    /// These PEM certificates only: for tests against a local server.
    Pem(Vec<u8>),
}

/// What a sync the person started may use.
#[derive(Clone)]
pub struct SyncAccess {
    pub policy: NetworkPolicy,
    /// A token for HTTPS remotes, sent as the password of HTTP basic auth.
    pub token: Option<String>,
    pub roots: Roots,
}

thread_local! {
    static ACTIVE: RefCell<Option<SyncAccess>> = const { RefCell::new(None) };
}

/// Run `f` with network access for Git on this thread. libgit2 creates its
/// transports on the calling thread, so they see `access`.
pub(crate) fn with_sync<T>(access: SyncAccess, f: impl FnOnce() -> T) -> T {
    register();
    let previous = ACTIVE.with(|a| a.replace(Some(access)));
    let out = f();
    ACTIVE.with(|a| *a.borrow_mut() = previous);
    out
}

fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: `register` must not race with libgit2 creating transports.
        // It runs once, inside `Once`, before any remote operation of this
        // crate, and every remote operation goes through `with_sync`, which
        // calls this first; nothing else in the app uses libgit2 remotes.
        #[allow(unsafe_code)]
        unsafe {
            let _ = git2::transport::register("https", |remote| {
                Transport::smart(remote, true, HttpsSubtransport::current()?)
            });
            let _ = git2::transport::register("http", |_| {
                Err(git2::Error::from_str(
                    "plain HTTP remotes are not allowed; use an https:// address",
                ))
            });
        }
    });
}

struct HttpsSubtransport {
    agent: ureq::Agent,
    access: SyncAccess,
}

impl HttpsSubtransport {
    fn current() -> Result<Self, git2::Error> {
        let access = ACTIVE.with(|a| a.borrow().clone()).ok_or_else(|| {
            git2::Error::from_str("Git network access is only available while you sync")
        })?;
        let roots = match &access.roots {
            Roots::Platform => ureq::tls::RootCerts::PlatformVerifier,
            Roots::Pem(pem) => {
                let certs: Result<Vec<_>, _> = ureq::tls::parse_pem(pem)
                    .filter_map(|item| match item {
                        Ok(ureq::tls::PemItem::Certificate(c)) => Some(Ok(c)),
                        Ok(_) => None,
                        Err(e) => Some(Err(e)),
                    })
                    .collect();
                let certs = certs.map_err(|e| git2::Error::from_str(&e.to_string()))?;
                ureq::tls::RootCerts::new_with_certs(&certs)
            }
        };
        let config = ureq::Agent::config_builder()
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots).build())
            .https_only(true)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_body(Some(Duration::from_secs(300)))
            .user_agent(format!(
                "git/2.0 (handu-data-studio {})",
                hds_core::APP_VERSION
            ))
            .build();
        Ok(Self {
            agent: ureq::Agent::new_with_config(config),
            access,
        })
    }
}

impl SmartSubtransport for HttpsSubtransport {
    fn action(
        &self,
        url: &str,
        action: Service,
    ) -> Result<Box<dyn SmartSubtransportStream>, git2::Error> {
        self.access
            .policy
            .check(NetworkPurpose::GitSync)
            .map_err(|e| git2::Error::from_str(&e.to_string()))?;
        let base = url.trim_end_matches('/');
        let (method_post, path, content_type, expect) = match action {
            Service::UploadPackLs => (
                false,
                "/info/refs?service=git-upload-pack",
                None,
                "application/x-git-upload-pack-advertisement",
            ),
            Service::UploadPack => (
                true,
                "/git-upload-pack",
                Some("application/x-git-upload-pack-request"),
                "application/x-git-upload-pack-result",
            ),
            Service::ReceivePackLs => (
                false,
                "/info/refs?service=git-receive-pack",
                None,
                "application/x-git-receive-pack-advertisement",
            ),
            Service::ReceivePack => (
                true,
                "/git-receive-pack",
                Some("application/x-git-receive-pack-request"),
                "application/x-git-receive-pack-result",
            ),
        };
        let (url_no_user, user) = split_user(&format!("{base}{path}"));
        let auth = self.access.token.as_ref().map(|t| {
            let user = user.unwrap_or_else(|| "x-access-token".into());
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{user}:{t}"))
            )
        });
        Ok(Box::new(HttpStream {
            agent: self.agent.clone(),
            url: url_no_user,
            post: method_post,
            content_type,
            expect,
            auth,
            body: Vec::new(),
            response: None,
        }))
    }

    fn close(&self) -> Result<(), git2::Error> {
        Ok(())
    }
}

/// Take a `user@` out of an https URL.
fn split_user(url: &str) -> (String, Option<String>) {
    if let Some(rest) = url.strip_prefix("https://")
        && let Some((user, host)) = rest.split_once('@')
        && !user.contains('/')
    {
        let name = user.split(':').next().unwrap_or(user).to_string();
        return (format!("https://{host}"), Some(name));
    }
    (url.to_string(), None)
}

struct HttpStream {
    agent: ureq::Agent,
    url: String,
    post: bool,
    content_type: Option<&'static str>,
    expect: &'static str,
    auth: Option<String>,
    body: Vec<u8>,
    response: Option<Box<dyn Read + Send>>,
}

fn io_err(msg: impl Into<String>) -> std::io::Error {
    std::io::Error::other(msg.into())
}

impl HttpStream {
    fn send(&mut self) -> std::io::Result<()> {
        let resp = if self.post {
            let mut req = self
                .agent
                .post(&self.url)
                .header("Accept", self.expect)
                .header("Content-Type", self.content_type.unwrap_or_default());
            if let Some(a) = &self.auth {
                req = req.header("Authorization", a);
            }
            req.send(std::mem::take(&mut self.body))
        } else {
            let mut req = self.agent.get(&self.url).header("Accept", "*/*");
            if let Some(a) = &self.auth {
                req = req.header("Authorization", a);
            }
            req.call()
        }
        .map_err(|e| io_err(format!("could not reach the remote: {e}")))?;
        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(io_err(if self.auth.is_some() {
                "the remote refused the token (HTTP {status}); check that it is valid and may write to this repository"
                    .replace("{status}", &status.to_string())
            } else {
                format!(
                    "the remote needs a token (HTTP {status}); add one in Source Control → Remotes"
                )
            }));
        }
        if !(200..300).contains(&status) {
            return Err(io_err(format!("the remote answered HTTP {status}")));
        }
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        if !ct.starts_with(self.expect) {
            return Err(io_err(
                "the remote is not a Git smart HTTP server (it may need a different address)",
            ));
        }
        let reader = resp.into_body().into_with_config().limit(u64::MAX).reader();
        self.response = Some(Box::new(reader));
        Ok(())
    }
}

impl Read for HttpStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.response.is_none() {
            self.send()?;
        }
        match self.response.as_mut() {
            Some(r) => r.read(buf),
            None => Ok(0),
        }
    }
}

impl Write for HttpStream {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if !self.post {
            return Err(io_err("unexpected request body"));
        }
        self.body.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_names_are_taken_out_of_urls() {
        assert_eq!(
            split_user("https://bob@example.com/r.git/info/refs"),
            (
                "https://example.com/r.git/info/refs".into(),
                Some("bob".into())
            )
        );
        assert_eq!(
            split_user("https://example.com/a@b/info/refs"),
            ("https://example.com/a@b/info/refs".into(), None)
        );
    }
}
