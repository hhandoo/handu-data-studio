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
    /// The host (`host` or `host:port`, lower case) the token belongs to.
    /// The token is only ever sent to this host: a request anywhere else
    /// while a token is set is refused, whatever the repository's
    /// configuration (`pushurl`, `insteadOf`) says.
    pub token_host: Option<String>,
    pub roots: Roots,
    /// Remotes that are folders on this computer which the person added or
    /// confirmed, as the URL text. A local remote that is not listed (for
    /// example one a shared project's `.git/config` names) is not synced
    /// with: it could be another of the person's repositories.
    pub local_remotes: Vec<String>,
}

impl SyncAccess {
    /// Access for syncing with `url`, with the token (if any) bound to the
    /// host of `url`.
    pub fn for_url(policy: NetworkPolicy, token: Option<String>, url: &str, roots: Roots) -> Self {
        Self {
            policy,
            token_host: token.as_ref().and_then(|_| url_host(url)),
            token,
            roots,
            local_remotes: Vec::new(),
        }
    }

    /// Also allow syncing with the folder `url` (as the person confirmed it).
    pub fn trust_local_remote(mut self, url: &str) -> Self {
        self.local_remotes.push(url.trim().to_string());
        self
    }
}

/// The host of an `https://` URL, lower case, without user name and
/// without the default port: `https://u@Host:443/x` → `host`,
/// `https://host:8443/x` → `host:8443`. `None` for anything else.
pub fn url_host(url: &str) -> Option<String> {
    let url = url.trim();
    let scheme = url.get(..8)?;
    if !scheme.eq_ignore_ascii_case("https://") {
        return None;
    }
    let authority = url[8..].split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host).to_string();
    (!host.is_empty() && !host.starts_with(':')).then_some(host)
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
            // libgit2's own `git://` transport is plain TCP and would not ask
            // the network policy; SSH is not supported. Custom transports are
            // looked up before the built-in ones, so these always refuse.
            for prefix in ["git", "ssh", "ssh+git", "git+ssh"] {
                let _ = git2::transport::register(prefix, |_| {
                    Err(git2::Error::from_str(
                        "only https:// remotes and folders on this computer are supported",
                    ))
                });
            }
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
            // A redirect never carries the token (also ureq's default).
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_body(Some(Duration::from_secs(300)))
            .user_agent(format!("git/2.0 (handu-forge {})", hds_core::APP_VERSION))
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
        if self.access.token.is_some() {
            let host = url_host(url);
            if host.is_none() || host != self.access.token_host {
                return Err(git2::Error::from_str(&format!(
                    "this remote's address goes to {}, not to {}, the host of the token; the token \
                     was not sent. Check the remote's address and push address",
                    host.as_deref().unwrap_or("an unknown host"),
                    self.access.token_host.as_deref().unwrap_or("no host"),
                )));
            }
        }
        let (url_no_user, user) = split_user(&format!("{base}{path}"));
        // Check the address that is actually requested, read by the HTTP
        // client's parser, not only the configured one (HDS-118).
        if self.access.token.is_some() {
            let host = request_host(&url_no_user);
            if host.is_none() || host != self.access.token_host {
                return Err(git2::Error::from_str(
                    "this remote's address could not be read safely; the token was not sent. \
                     Check the remote's address and push address",
                ));
            }
        }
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
///
/// The authority ends at the first `/`, `?` or `#`, exactly as in
/// [`url_host`]: an `@` after it is part of the path or query, not a user
/// name. Splitting at an `@` anywhere would let `https://github.com?@evil/r`
/// pass the host check as github.com and then be requested from `evil`.
fn split_user(url: &str) -> (String, Option<String>) {
    if let Some(rest) = url.strip_prefix("https://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        if let Some((user, host)) = authority.rsplit_once('@') {
            let name = user.split(':').next().unwrap_or(user).to_string();
            return (format!("https://{host}{tail}"), Some(name));
        }
    }
    (url.to_string(), None)
}

/// The host that the HTTP client will connect to for `url`, read with the
/// client's own URI parser, lower-cased and without the default port.
fn request_host(url: &str) -> Option<String> {
    let uri: ureq::http::Uri = url.parse().ok()?;
    if !uri.scheme_str()?.eq_ignore_ascii_case("https") {
        return None;
    }
    let host = uri.host()?.to_ascii_lowercase();
    match uri.port_u16() {
        None | Some(443) => Some(host),
        Some(port) => Some(format!("{host}:{port}")),
    }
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

    #[test]
    fn an_at_sign_after_the_authority_is_not_a_user_name() {
        for url in [
            "https://github.com?@attacker.example/org/r.git/info/refs",
            "https://github.com#@attacker.example/org/r.git/info/refs",
            "https://github.com:443?@attacker.example/org/r.git/info/refs",
        ] {
            let (request, user) = split_user(url);
            assert_eq!(user, None, "{url}");
            assert_eq!(request, url);
            assert_eq!(url_host(url).as_deref(), Some("github.com"), "{url}");
            // The host that would be contacted is the host that was checked.
            assert_eq!(
                request_host(&request).as_deref(),
                Some("github.com"),
                "{url}"
            );
        }
    }

    #[test]
    fn the_checked_host_and_the_requested_host_agree() {
        for url in [
            "https://bob@github.com/a/b.git/info/refs",
            "https://bob:x@GitHub.com:443/a/b.git/info/refs",
            "https://h.example?x=@evil/info/refs",
            "https://h.example:8443/r/info/refs",
        ] {
            let (request, _) = split_user(url);
            assert_eq!(request_host(&request), url_host(url), "{url}");
        }
        assert_eq!(request_host("http://github.com/r"), None);
    }
}

#[cfg(test)]
mod transport_override_tests {
    use super::*;

    /// libgit2's built-in `git://` transport is plain TCP that the network
    /// policy would not see. A local listener records whether anything
    /// connects (and drops what does, so a regression fails, not hangs).
    #[test]
    fn git_and_ssh_transports_are_replaced_by_refusals() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let connected = std::sync::Arc::new(AtomicBool::new(false));
        let flag = connected.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                flag.store(true, Ordering::SeqCst);
                drop(stream);
            }
        });
        let access = SyncAccess::for_url(NetworkPolicy::default(), None, "", Roots::Platform);
        let dir = tempfile::tempdir().expect("tmp");
        let repo = git2::Repository::init(dir.path()).expect("init");
        for scheme in ["git", "ssh", "git+ssh", "ssh+git"] {
            let url = format!("{scheme}://git@127.0.0.1:{port}/r.git");
            let failed = with_sync(access.clone(), || {
                let mut r = repo.remote_anonymous(&url).expect("remote");
                r.connect(git2::Direction::Fetch).is_err()
            });
            assert!(failed, "{url}");
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !connected.load(Ordering::SeqCst),
            "a plain TCP connection was made"
        );
    }
}
