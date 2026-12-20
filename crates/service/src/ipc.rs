//! Local IPC between the app (or the `hds-runtime` command) and the
//! background runtime: JSON-RPC 2.0, one request per connection, one line
//! each way.
//!
//! - **Unix (Linux, macOS):** a Unix domain socket in `<data>/runtime/`,
//!   a folder only the user can open (0700); the socket is 0600. There is
//!   no TCP listener.
//! - Every request carries a **token** (`params.token`): a random value the
//!   runtime writes to `<data>/runtime/token` (0600) each time it starts.
//!   Only a process that can read the user's data folder can call it.
//! - **Windows:** not built yet (a named pipe with an ACL is planned); the
//!   runtime refuses to start there.
//!
//! Methods: `status`, `poke`, `app_started`, `cancel_run {run_id}`,
//! `cancel_trigger_runs {trigger_id}`, `shutdown`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Longest request or response line.
pub const MAX_MESSAGE: usize = 64 * 1024;

/// Error codes of the protocol (JSON-RPC's own, and ours from -32000).
pub mod codes {
    pub const PARSE: i64 = -32700;
    pub const INVALID: i64 = -32600;
    pub const NO_METHOD: i64 = -32601;
    pub const BAD_PARAMS: i64 = -32602;
    pub const FAILED: i64 = -32000;
    pub const BAD_TOKEN: i64 = -32001;
}

/// The runtime's folder and the files in it.
#[derive(Debug, Clone)]
pub struct RuntimeDir {
    pub dir: PathBuf,
}

impl RuntimeDir {
    /// `<data_dir>/runtime`.
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("runtime"),
        }
    }
    pub fn socket(&self) -> PathBuf {
        self.dir.join("hds-runtime.sock")
    }
    pub fn token(&self) -> PathBuf {
        self.dir.join("token")
    }
    /// Held (OS file lock) by the running runtime: one per data folder.
    pub fn lock(&self) -> PathBuf {
        self.dir.join("runtime.lock")
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub jsonrpc: String,
    pub id: Value,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: String,
    pub id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum IpcError {
    /// No runtime answers (no socket, or nobody listening).
    #[error("the background runtime is not running")]
    NotRunning,
    #[error("the background runtime refused the request: {0}")]
    Refused(String),
    #[error("talking to the background runtime failed: {0}")]
    Io(String),
    #[error("the background runtime is not available on this platform yet")]
    Unsupported,
}

/// What the runtime does with a request (the token is already checked).
pub trait Handler: Send + Sync {
    fn call(&self, method: &str, params: &Value) -> Result<Value, RpcError>;
}

/// Whether two tokens are equal, in time that does not depend on where
/// they differ.
fn same_token(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Answer one request line.
pub fn answer(line: &str, token: &str, handler: &dyn Handler) -> Response {
    let fail = |id: Value, code: i64, message: &str| Response {
        jsonrpc: "2.0".into(),
        id,
        result: None,
        error: Some(RpcError {
            code,
            message: message.into(),
        }),
    };
    let req: Request = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(_) => {
            return fail(
                Value::Null,
                codes::PARSE,
                "the request is not valid JSON-RPC",
            );
        }
    };
    if req.jsonrpc != "2.0" {
        return fail(req.id, codes::INVALID, "jsonrpc must be \"2.0\"");
    }
    let given = req
        .params
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !same_token(given, token) {
        return fail(req.id, codes::BAD_TOKEN, "the token is not valid");
    }
    match handler.call(&req.method, &req.params) {
        Ok(v) => Response {
            jsonrpc: "2.0".into(),
            id: req.id,
            result: Some(v),
            error: None,
        },
        Err(e) => Response {
            jsonrpc: "2.0".into(),
            id: req.id,
            result: None,
            error: Some(e),
        },
    }
}

#[cfg(unix)]
pub use unix::{Client, Server};

#[cfg(unix)]
mod unix {
    use std::fs::{File, OpenOptions};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{Handler, IpcError, MAX_MESSAGE, Response, RuntimeDir, answer};

    /// Longest socket path the OS accepts, with a margin (104 on macOS).
    const MAX_SOCKET_PATH: usize = 100;

    fn io(e: impl std::fmt::Display) -> IpcError {
        IpcError::Io(e.to_string())
    }

    /// Read one line of at most [`MAX_MESSAGE`] bytes.
    fn read_line(stream: &UnixStream) -> std::io::Result<String> {
        let mut line = String::new();
        BufReader::new(stream.take(MAX_MESSAGE as u64 + 1)).read_line(&mut line)?;
        if line.len() > MAX_MESSAGE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "message too long",
            ));
        }
        Ok(line)
    }

    /// Create the runtime folder (0700), refusing one owned by another user.
    fn private_dir(rt: &RuntimeDir) -> Result<(), IpcError> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&rt.dir)
            .map_err(io)?;
        std::fs::set_permissions(&rt.dir, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
        Ok(())
    }

    /// The listening side, held by the running runtime.
    pub struct Server {
        listener: UnixListener,
        token: String,
        rt: RuntimeDir,
        _lock: File,
    }

    impl Server {
        /// Take the runtime lock, write a new token and listen. Fails when
        /// another runtime holds the lock for this data folder.
        pub fn bind(rt: &RuntimeDir) -> Result<Self, IpcError> {
            let socket = rt.socket();
            if socket.as_os_str().len() > MAX_SOCKET_PATH {
                return Err(IpcError::Io(format!(
                    "the data folder path is too long for a local socket ({})",
                    socket.display()
                )));
            }
            private_dir(rt)?;
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .mode(0o600)
                .open(rt.lock())
                .map_err(io)?;
            if lock.try_lock().is_err() {
                return Err(IpcError::Refused(
                    "another background runtime is already running for this data folder".into(),
                ));
            }
            let me = lock.metadata().map_err(io)?.uid();
            let dir_owner = std::fs::metadata(&rt.dir).map_err(io)?.uid();
            if me != dir_owner {
                return Err(IpcError::Refused(format!(
                    "{} belongs to another user",
                    rt.dir.display()
                )));
            }
            // A new token for this start, written then moved into place.
            let token = format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            let tmp = rt.dir.join("token.new");
            let _ = std::fs::remove_file(&tmp);
            {
                let mut f = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(&tmp)
                    .map_err(io)?;
                f.write_all(token.as_bytes()).map_err(io)?;
                f.sync_all().map_err(io)?;
            }
            std::fs::rename(&tmp, rt.token()).map_err(io)?;
            // We hold the lock, so a socket file left here is stale.
            let _ = std::fs::remove_file(&socket);
            let listener = UnixListener::bind(&socket).map_err(io)?;
            std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))
                .map_err(io)?;
            listener.set_nonblocking(true).map_err(io)?;
            Ok(Self {
                listener,
                token,
                rt: rt.clone(),
                _lock: lock,
            })
        }

        /// Answer requests until `stop` is set. Requests are answered one at
        /// a time; a client that does not send its line within two seconds
        /// is dropped.
        pub fn serve(&self, handler: Arc<dyn Handler>, stop: Arc<AtomicBool>) {
            while !stop.load(Ordering::SeqCst) {
                match self.listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let response = match read_line(&stream) {
                            Ok(line) => answer(line.trim_end(), &self.token, handler.as_ref()),
                            Err(_) => continue,
                        };
                        if let Ok(mut text) = serde_json::to_string(&response) {
                            text.push('\n');
                            let mut s = &stream;
                            let _ = s.write_all(text.as_bytes());
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(e) => {
                        tracing::warn!("the runtime socket failed: {e}");
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.rt.socket());
            let _ = std::fs::remove_file(self.rt.token());
        }
    }

    /// The calling side (the app, or `hds-runtime status`).
    #[derive(Debug, Clone)]
    pub struct Client {
        rt: RuntimeDir,
        timeout: Duration,
    }

    impl Client {
        pub fn new(rt: RuntimeDir) -> Self {
            Self {
                rt,
                timeout: Duration::from_secs(3),
            }
        }

        /// Call `method` with `params` (an object; the token is added).
        pub fn call(&self, method: &str, params: Value) -> Result<Value, IpcError> {
            let socket = self.rt.socket();
            let mut stream = match UnixStream::connect(&socket) {
                Ok(s) => s,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    return Err(IpcError::NotRunning);
                }
                Err(e) => return Err(io(e)),
            };
            let token = std::fs::read_to_string(self.rt.token()).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    IpcError::NotRunning
                } else {
                    io(e)
                }
            })?;
            let mut params = match params {
                Value::Object(m) => m,
                Value::Null => serde_json::Map::new(),
                _ => return Err(IpcError::Io("params must be an object".into())),
            };
            params.insert("token".into(), Value::String(token.trim().to_string()));
            let req = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
            stream.set_read_timeout(Some(self.timeout)).map_err(io)?;
            stream.set_write_timeout(Some(self.timeout)).map_err(io)?;
            let mut line = serde_json::to_string(&req).map_err(io)?;
            line.push('\n');
            stream.write_all(line.as_bytes()).map_err(io)?;
            let text = read_line(&stream).map_err(io)?;
            if text.is_empty() {
                return Err(IpcError::Io("the runtime closed the connection".into()));
            }
            let resp: Response = serde_json::from_str(text.trim_end()).map_err(io)?;
            match (resp.result, resp.error) {
                (_, Some(e)) => Err(IpcError::Refused(e.message)),
                (Some(v), None) => Ok(v),
                (None, None) => Ok(Value::Null),
            }
        }
    }
}

/// Stand-ins where the IPC is not built.
#[cfg(not(unix))]
mod other {
    use serde_json::Value;

    use super::{IpcError, RuntimeDir};

    #[derive(Debug, Clone)]
    pub struct Client;

    impl Client {
        pub fn new(_: RuntimeDir) -> Self {
            Self
        }
        pub fn call(&self, _: &str, _: Value) -> Result<Value, IpcError> {
            Err(IpcError::Unsupported)
        }
    }
}

#[cfg(not(unix))]
pub use other::Client;
