//! A Jupyter kernel process (`python -m ipykernel_launcher -f conn.json`)
//! and the client side of its five channels: Unix sockets in a private
//! folder on Unix, 127.0.0.1 ports on Windows (see [`Transport`]).
//!
//! Each kernel has its own small Tokio runtime. Reader tasks decode and
//! verify every message from the shell, iopub, stdin and control channels
//! into one queue; `execute` takes the messages that answer its request.
//! Public methods are blocking, for the bridge's worker threads.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use zeromq::util::PeerIdentity;
use zeromq::{
    DealerSendHalf, DealerSocket, ReqSocket, Socket, SocketOptions, SocketRecv, SocketSend,
    SubSocket, ZmqMessage,
};

use crate::error::{KernelError, KernelResult};
use crate::output::Output;
use crate::wire::{self, Message, Signer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Shell,
    IoPub,
    Stdin,
    Control,
}

/// How to start a kernel.
#[derive(Debug, Clone)]
pub struct KernelSpec {
    pub python: PathBuf,
    /// The kernel's working folder (the notebook's folder). The process
    /// starts elsewhere and moves here once IPython has started.
    pub cwd: PathBuf,
    /// Where the connection file, the kernel log and IPython's settings go.
    pub runtime_dir: PathBuf,
    /// Extra environment variables.
    pub env: Vec<(String, String)>,
    /// Folders put on `PYTHONPATH` (the hds SDK).
    pub pythonpath: Vec<PathBuf>,
    pub startup_timeout: Duration,
    /// Operating-system limits on the kernel process (D14).
    pub limits: KernelLimits,
}

/// Limits the operating system enforces on a kernel process. They are set
/// as both the soft and the hard limit before ipykernel starts, so code in
/// the kernel cannot raise them. Enforced on Linux and other Unix systems
/// ([`LIMITS_ENFORCED`]); on Windows they are not applied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KernelLimits {
    /// The most memory (address space) the kernel may use, in MiB. Past it,
    /// allocations fail with `MemoryError`.
    pub memory_mb: Option<u64>,
    /// The most processor time the kernel may use, in seconds. Past it, the
    /// operating system stops the kernel.
    pub cpu_secs: Option<u64>,
    /// No network access: the kernel, and every process it starts, may not
    /// create any internet socket (TCP, UDP, raw or other), so it can neither
    /// connect nor bind, listen or accept. Local (Unix) sockets still work.
    /// Enforced on Linux 6.7 or later with Landlock and a seccomp filter
    /// ([`NETWORK_BLOCK_AVAILABLE`]); where it cannot be enforced the kernel
    /// does not start.
    pub block_network: bool,
}

impl KernelLimits {
    pub fn is_none(&self) -> bool {
        self.memory_mb.is_none() && self.cpu_secs.is_none() && !self.block_network
    }
}

/// Whether [`KernelLimits`] are enforced on this platform.
pub const LIMITS_ENFORCED: bool = cfg!(unix);

/// Whether [`KernelLimits::block_network`] can be enforced on this platform.
/// It also needs Landlock network rules (Linux 6.7 or later) at run time:
/// without them a kernel that must not reach the network does not start.
pub const NETWORK_BLOCK_AVAILABLE: bool = cfg!(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
));

/// Checks the Python version, sets the limits, then runs ipykernel as
/// `python -m ipykernel_launcher` would. A limit that cannot be set stops
/// the start: a kernel never runs without the limits it was given.
///
/// Arguments: memory MiB, processor seconds (0: none), then `block` when
/// the network is blocked (`-` otherwise).
///
/// Python 3.11 or newer is required (HDS-116): only there does
/// `PYTHONSAFEPATH` keep the working folder (the notebook's) off the import
/// path of every Python the kernel starts, such as multiprocessing workers,
/// `%pip` or Spark's Python workers. The check runs before anything but
/// `sys` is imported.
///
/// The network block (Linux, ADR-0047) is two layers, both inherited by
/// every process the kernel starts and impossible to lift from inside:
/// - A seccomp filter allows only Unix and netlink sockets: no TCP, UDP,
///   raw, SCTP or other internet socket can even be created, so none can
///   connect, bind, listen or accept (F28: `listen()` on a socket that was
///   never bound picks a port itself, which a bind rule never sees). It also
///   refuses io_uring (which could create sockets past the filter), TCP Fast
///   Open sends and system calls of another architecture. The kernel's own
///   channels are Unix sockets (see [`Transport`]), so it needs no port.
/// - Landlock handles TCP connect and bind with no port allowed, a second
///   wall should a TCP socket ever be created.
const BOOTSTRAP: &str = r#"import sys
if sys.version_info < (3, 11) or not sys.flags.safe_path:
    raise SystemExit("hds: notebooks need Python 3.11 or newer (this is Python %d.%d): "
                     "only from 3.11 are files beside a notebook kept off the import path "
                     "of the Pythons it starts; choose a newer Python in Notebooks > Python"
                     % sys.version_info[:2])
import runpy
def _hds_block_network():
    import ctypes, os, platform, struct
    libc = ctypes.CDLL(None, use_errno=True)
    libc.syscall.restype = ctypes.c_long
    def fail(what):
        raise SystemExit("hds: could not block network access (" + what + ", errno "
                         + str(ctypes.get_errno()) + "); the kernel was not started")
    machine = platform.machine().lower()
    if machine in ("x86_64", "amd64"):
        arch, nr = 0xC000003E, (41, 44, 46, 307)
    elif machine in ("aarch64", "arm64"):
        arch, nr = 0xC00000B7, (198, 206, 211, 269)
    else:
        raise SystemExit("hds: network blocking is not available on " + machine + "; the kernel was not started")
    sock_nr, sendto_nr, sendmsg_nr, sendmmsg_nr = nr
    if libc.syscall(444, None, ctypes.c_size_t(0), 1) < 4:
        fail("Landlock network rules need Linux 6.7 or later")
    class Ruleset(ctypes.Structure):
        _fields_ = [("fs", ctypes.c_uint64), ("net", ctypes.c_uint64)]
    ruleset = Ruleset(0, 3)
    fd = libc.syscall(444, ctypes.byref(ruleset), ctypes.c_size_t(ctypes.sizeof(ruleset)), 0)
    if fd < 0:
        fail("landlock_create_ruleset")
    if libc.prctl(38, 1, 0, 0, 0) != 0:
        fail("PR_SET_NO_NEW_PRIVS")
    if libc.syscall(446, fd, 0) != 0:
        fail("landlock_restrict_self")
    os.close(fd)
    ALLOW, LD, JEQ, JGE, JSET, RET = 0x7FFF0000, 0x20, 0x15, 0x35, 0x45, 0x06
    EPERM, EAFNOSUPPORT = 0x00050001, 0x00050061
    prog, labels = [], {}
    def op(code, k=0, jt=0, jf=0):
        prog.append((code, jt, jf, k))
    def at(name):
        labels[name] = len(prog)
    op(LD, 4); op(JEQ, arch, 1, 0); op(RET, EPERM)
    op(LD, 0); op(JGE, 0x40000000, "eperm")
    op(JEQ, 425, "eperm")
    op(JEQ, sock_nr, "socket")
    op(JEQ, sendto_nr, "flags3"); op(JEQ, sendmmsg_nr, "flags3"); op(JEQ, sendmsg_nr, "flags2")
    op(RET, ALLOW)
    at("socket"); op(LD, 16)
    op(JEQ, 1, "allow"); op(JEQ, 16, "allow")
    op(JEQ, 2, "eperm"); op(JEQ, 10, "eperm")
    op(RET, EAFNOSUPPORT)
    at("flags3"); op(LD, 40); op(JSET, 0x20000000, "eperm", "allow")
    at("flags2"); op(LD, 32); op(JSET, 0x20000000, "eperm", "allow")
    at("allow"); op(RET, ALLOW)
    at("eperm"); op(RET, EPERM)
    def rel(i, t):
        return labels[t] - i - 1 if isinstance(t, str) else t
    code = b"".join(struct.pack("=HBBI", c, rel(i, jt), rel(i, jf), k) for i, (c, jt, jf, k) in enumerate(prog))
    buf = ctypes.create_string_buffer(code, len(code))
    class Fprog(ctypes.Structure):
        _fields_ = [("len", ctypes.c_ushort), ("filter", ctypes.c_void_p)]
    fprog = Fprog(len(prog), ctypes.addressof(buf))
    if libc.prctl(22, 2, ctypes.byref(fprog), 0, 0) != 0:
        fail("seccomp")
def _hds_limit(name, value):
    import resource
    kind = getattr(resource, name)
    soft, hard = resource.getrlimit(kind)
    if hard != resource.RLIM_INFINITY:
        value = min(value, hard)
    resource.setrlimit(kind, (value, value))
_hds_mem, _hds_cpu, _hds_net = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
if _hds_mem:
    _hds_limit("RLIMIT_AS", _hds_mem * 1024 * 1024)
if _hds_cpu:
    _hds_limit("RLIMIT_CPU", _hds_cpu)
if _hds_net != "-":
    _hds_block_network()
sys.argv = ["ipykernel_launcher"] + sys.argv[4:]
del _hds_limit, _hds_block_network, _hds_mem, _hds_cpu, _hds_net
runpy.run_module("ipykernel_launcher", run_name="__main__", alter_sys=True)
"#;

/// How the app and a kernel talk.
///
/// On Unix, ZeroMQ's `ipc` transport: Unix sockets in a folder only this
/// user can open (F43, HDS-071), so no other local account can read the
/// kernel's output, take over its channels, or take its ports first (C80).
/// On Windows, loopback TCP, with ports ipykernel binds itself and writes
/// back to the connection file, so no port is free between being chosen and
/// being bound (C80). A Windows loopback port has no owner check: another
/// account on the same computer can still connect to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transport {
    Ipc,
    Tcp,
}

impl Transport {
    pub(crate) fn platform() -> Self {
        if cfg!(unix) { Self::Ipc } else { Self::Tcp }
    }
}

/// The longest local socket path used, kept under the operating systems'
/// limits (107 bytes on Linux, 103 on macOS).
const MAX_SOCKET_PATH: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ConnectionInfo {
    /// `127.0.0.1` for TCP; for `ipc`, the path the channels' socket files
    /// start with (`<ip>-<port>`).
    ip: String,
    transport: String,
    signature_scheme: String,
    key: String,
    shell_port: u16,
    iopub_port: u16,
    stdin_port: u16,
    control_port: u16,
    hb_port: u16,
    #[serde(default)]
    kernel_name: String,
}

impl ConnectionInfo {
    fn ports(&self) -> [u16; 5] {
        [
            self.shell_port,
            self.iopub_port,
            self.stdin_port,
            self.control_port,
            self.hb_port,
        ]
    }

    fn endpoint(&self, port: u16) -> String {
        if self.transport == "ipc" {
            format!("ipc://{}-{port}", self.ip)
        } else {
            format!("tcp://{}:{port}", self.ip)
        }
    }

    /// The socket files of an `ipc` kernel.
    fn socket_files(&self) -> Vec<PathBuf> {
        if self.transport != "ipc" {
            return Vec::new();
        }
        self.ports()
            .iter()
            .map(|p| PathBuf::from(format!("{}-{p}", self.ip)))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecStatus {
    Ok,
    Error,
    /// Not run, because an earlier request failed or the kernel was interrupted.
    Aborted,
}

#[derive(Debug, Clone)]
pub struct ExecuteOutcome {
    pub status: ExecStatus,
    pub execution_count: Option<i64>,
    pub elapsed: Duration,
}

/// Receives what a running cell produces.
pub trait ExecuteHandler {
    fn output(&mut self, output: Output);
    /// The cell asked for input (`input()`, or an hds SDK call). The answer
    /// is sent back to the kernel.
    fn input(&mut self, prompt: &str, password: bool) -> String;
}

pub struct Kernel {
    spec: KernelSpec,
    rt: Runtime,
    child: parking_lot::Mutex<Child>,
    session: String,
    signer: Signer,
    conn: ConnectionInfo,
    conn_file: PathBuf,
    shell: AsyncMutex<DealerSendHalf>,
    stdin: AsyncMutex<DealerSendHalf>,
    control: AsyncMutex<DealerSendHalf>,
    inbox: AsyncMutex<mpsc::UnboundedReceiver<(Channel, Message)>>,
    exec_lock: parking_lot::Mutex<()>,
    refused: std::sync::Arc<AtomicU64>,
    info: Value,
    /// The private folder of the socket files, when the runtime folder's
    /// path is too long for them. Removed with the kernel.
    _socket_dir: Option<tempfile::TempDir>,
}

/// Where an `ipc` kernel's socket files go: `<runtime>/k-<id>-<n>`, in the
/// app's private runtime folder, or, when that path is too long for a local
/// socket, in a new private temporary folder.
fn socket_prefix(
    runtime_dir: &Path,
    id: &str,
) -> KernelResult<(String, Option<tempfile::TempDir>)> {
    let name = format!("k-{}", &id[..12]);
    let fits = |p: &Path| {
        p.to_str()
            .filter(|s| s.len() + 2 <= MAX_SOCKET_PATH)
            .map(str::to_string)
    };
    if let Some(p) = fits(&runtime_dir.join(&name)) {
        return Ok((p, None));
    }
    // Made readable by this user only (0700).
    let mut builder = tempfile::Builder::new();
    builder.prefix("hds-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir().map_err(|e| {
        KernelError::Start(format!("no private folder for the kernel's sockets: {e}"))
    })?;
    match fits(&dir.path().join(&name)) {
        Some(p) => Ok((p, Some(dir))),
        None => Err(KernelError::Start(format!(
            "the folders for the kernel's sockets ({} and {}) have paths too long for local sockets",
            runtime_dir.display(),
            dir.path().display()
        ))),
    }
}

/// The connection file once ipykernel has bound its TCP ports and written
/// them back (it does so before it answers any request).
fn bound_ports(
    conn_file: &Path,
    child: &parking_lot::Mutex<Child>,
    deadline: Instant,
    log_path: &Path,
) -> KernelResult<ConnectionInfo> {
    loop {
        // A file read while it is being written does not parse: read again.
        if let Some(c) = fs::read_to_string(conn_file)
            .ok()
            .and_then(|t| serde_json::from_str::<ConnectionInfo>(&t).ok())
            .filter(|c| c.ports().iter().all(|&p| p != 0))
        {
            return Ok(c);
        }
        match child.lock().try_wait() {
            Ok(Some(st)) => {
                return Err(KernelError::Start(format!(
                    "Python exited ({st}): {}",
                    log_tail(log_path)
                )));
            }
            Ok(None) => {}
            Err(e) => return Err(KernelError::Start(e.to_string())),
        }
        if Instant::now() >= deadline {
            return Err(KernelError::Timeout(
                "waiting for the kernel to choose its ports".into(),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn write_private(path: &Path, text: &str) -> KernelResult<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    let mut f = opts.open(path).map_err(|e| KernelError::io(path, e))?;
    f.write_all(text.as_bytes())
        .map_err(|e| KernelError::io(path, e))
}

/// Create `dir` (and its parents) readable by this user only on Unix:
/// connection files, logs and staged data of kernels live there.
pub fn create_private_dir(dir: &Path) -> KernelResult<()> {
    fs::create_dir_all(dir).map_err(|e| KernelError::io(dir, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| KernelError::io(dir, e))?;
    }
    Ok(())
}

/// The IPython startup file that moves a fresh kernel into the notebook's
/// folder. The kernel process starts in the app's private runtime folder,
/// so nothing in the notebook's folder (a planted `ipykernel_launcher.py`,
/// `json.py` or `pandas.py` in a shared project) is imported while Python
/// and IPython start, before the notebook is trusted. Afterwards the folder
/// is the working folder, for relative paths, but it is not searched for
/// imports: trust covers a notebook's cells, not the other files beside it,
/// so a module planted or changed there by a collaborator must not run
/// inside a trusted notebook or a scheduled run (HDS-116). A notebook that
/// imports its project's own modules adds the folder to `sys.path` in a
/// cell, where that choice is reviewed with the rest of its code. It also
/// registers the `%%spark_sql` cell magic (ADR-0053).
const STARTUP_SCRIPT: &str = r#"# Written by handuFORGE at every kernel start.
import os as _hds_os, sys as _hds_sys
_hds_dir = _hds_os.environ.pop("HDS_NOTEBOOK_DIR", None)
_hds_here = _hds_os.getcwd()
_hds_sys.path[:] = [p for p in _hds_sys.path if p not in ("", ".", _hds_here)]
if _hds_dir:
    _hds_os.chdir(_hds_dir)
del _hds_os, _hds_sys, _hds_dir, _hds_here

def _hds_spark_sql(line, cell):
    """%%spark_sql [rows]: run the cell as Spark SQL and show up to rows rows (1000)."""
    import hds
    rows = int(line.strip() or 1000)
    if rows < 1:
        raise ValueError("%%spark_sql takes the number of rows to show, 1 or more")
    return hds.spark_sql(cell).limit(rows).toPandas()

get_ipython().register_magic_function(_hds_spark_sql, "cell", "spark_sql")
del _hds_spark_sql
"#;

fn to_zmq(frames: Vec<bytes::Bytes>) -> KernelResult<ZmqMessage> {
    ZmqMessage::try_from(frames).map_err(|e| KernelError::Protocol(e.to_string()))
}

fn spawn_reader<S>(
    mut socket: S,
    channel: Channel,
    signer: Signer,
    tx: mpsc::UnboundedSender<(Channel, Message)>,
    refused: std::sync::Arc<AtomicU64>,
) where
    S: SocketRecv + Send + 'static,
{
    tokio::spawn(async move {
        while let Ok(m) = socket.recv().await {
            match wire::decode(&m.into_vec(), &signer) {
                Ok(msg) => {
                    if tx.send((channel, msg)).is_err() {
                        break;
                    }
                }
                // Unsigned or malformed messages are refused, and counted.
                Err(_) => {
                    refused.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    });
}

fn log_tail(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.trim_end().lines().collect();
    lines[lines.len().saturating_sub(10)..].join("\n")
}

impl Kernel {
    pub fn start(spec: KernelSpec) -> KernelResult<Kernel> {
        Self::start_with(spec, Transport::platform())
    }

    pub(crate) fn start_with(spec: KernelSpec, transport: Transport) -> KernelResult<Kernel> {
        if spec.limits.block_network && (!NETWORK_BLOCK_AVAILABLE || transport != Transport::Ipc) {
            return Err(KernelError::Start(
                "Python must not reach the network (offline mode or Notebooks > Python), \
                 and this operating system cannot enforce that yet: the kernel was not started"
                    .into(),
            ));
        }
        create_private_dir(&spec.runtime_dir)?;
        let startup = spec.runtime_dir.join("ipython/profile_default/startup");
        fs::create_dir_all(&startup).map_err(|e| KernelError::io(&startup, e))?;
        write_private(&startup.join("00-hds-workdir.py"), STARTUP_SCRIPT)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (ip, ports, socket_dir) = match transport {
            Transport::Ipc => {
                let (prefix, dir) = socket_prefix(&spec.runtime_dir, &id)?;
                (prefix, [1, 2, 3, 4, 5], dir)
            }
            // ipykernel binds free ports itself and writes them back.
            Transport::Tcp => ("127.0.0.1".to_string(), [0; 5], None),
        };
        let mut conn = ConnectionInfo {
            ip,
            transport: match transport {
                Transport::Ipc => "ipc",
                Transport::Tcp => "tcp",
            }
            .into(),
            signature_scheme: "hmac-sha256".into(),
            key: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
            shell_port: ports[0],
            iopub_port: ports[1],
            stdin_port: ports[2],
            control_port: ports[3],
            hb_port: ports[4],
            kernel_name: String::new(),
        };
        let conn_file = spec.runtime_dir.join(format!("kernel-{id}.json"));
        let text = serde_json::to_string(&conn).map_err(|e| KernelError::Start(e.to_string()))?;
        write_private(&conn_file, &text)?;
        let log_path = spec.runtime_dir.join(format!("kernel-{id}.log"));
        let log = fs::File::create(&log_path).map_err(|e| KernelError::io(&log_path, e))?;
        let log_err = log.try_clone().map_err(|e| KernelError::io(&log_path, e))?;

        let mut cmd = Command::new(&spec.python);
        let enforced = |v: Option<u64>| if LIMITS_ENFORCED { v.unwrap_or(0) } else { 0 };
        cmd.arg("-c")
            .arg(BOOTSTRAP)
            .arg(enforced(spec.limits.memory_mb).to_string())
            .arg(enforced(spec.limits.cpu_secs).to_string())
            .arg(if spec.limits.block_network {
                "block"
            } else {
                "-"
            })
            .arg("-f")
            .arg(&conn_file)
            // Not the notebook's folder: see STARTUP_SCRIPT.
            .current_dir(&spec.runtime_dir)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_err)
            .env_remove("PYTHONHOME")
            .env_remove("PYTHONSTARTUP")
            // The kernel exits if the app does.
            .env("JPY_PARENT_PID", std::process::id().to_string())
            // IPython profile and startup scripts of the app's own, not ~/.ipython.
            .env("IPYTHONDIR", spec.runtime_dir.join("ipython"))
            .env("PYTHONUNBUFFERED", "1")
            // Not even the runtime folder goes on sys.path, in the kernel
            // or in any Python it starts (BOOTSTRAP checks it took effect).
            .env("PYTHONSAFEPATH", "1")
            .env("HDS_NOTEBOOK_DIR", &spec.cwd);
        let pythonpath = std::env::join_paths(&spec.pythonpath)
            .map_err(|e| KernelError::Start(e.to_string()))?;
        cmd.env("PYTHONPATH", pythonpath);
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let child = cmd.spawn().map_err(|e| {
            let _ = fs::remove_file(&conn_file);
            KernelError::Start(format!("could not run {}: {e}", spec.python.display()))
        })?;
        let child = parking_lot::Mutex::new(child);
        let deadline = Instant::now() + spec.startup_timeout;
        let stop = |e: KernelError, child: &parking_lot::Mutex<Child>, conn: &ConnectionInfo| {
            let mut c = child.lock();
            // It may have exited already; either way it must not linger.
            let _ = c.kill();
            let _ = c.wait();
            let _ = fs::remove_file(&conn_file);
            for f in conn.socket_files() {
                let _ = fs::remove_file(f);
            }
            e
        };
        if transport == Transport::Tcp {
            conn = match bound_ports(&conn_file, &child, deadline, &log_path) {
                Ok(c) => c,
                Err(e) => return Err(stop(e, &child, &conn)),
            };
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("hds-kernel")
            .enable_all()
            .build()
            .map_err(|e| KernelError::Start(e.to_string()))?;
        let signer = Signer::new(&conn.key);
        let session = uuid::Uuid::new_v4().simple().to_string();
        let refused = std::sync::Arc::new(AtomicU64::new(0));

        let exited = |child: &parking_lot::Mutex<Child>| -> Option<String> {
            match child.lock().try_wait() {
                Ok(Some(st)) => Some(st.to_string()),
                Ok(None) => None,
                Err(e) => Some(e.to_string()),
            }
        };

        let connected = rt.block_on(async {
            let connect_once = || async {
                let opts = || {
                    let mut o = SocketOptions::default();
                    o.connect_timeout(spec.startup_timeout);
                    o
                };
                // The kernel sends input requests to the identity that made
                // the shell request, so shell and stdin share one identity.
                let identity: PeerIdentity = session
                    .parse()
                    .map_err(|e: zeromq::ZmqError| KernelError::Start(e.to_string()))?;
                let with_identity = || {
                    let mut o = opts();
                    o.peer_identity(identity.clone());
                    o
                };
                let ep = |p: u16| conn.endpoint(p);
                let mut shell = DealerSocket::with_options(with_identity());
                shell.connect(&ep(conn.shell_port)).await?;
                let mut stdin = DealerSocket::with_options(with_identity());
                stdin.connect(&ep(conn.stdin_port)).await?;
                let mut control = DealerSocket::with_options(opts());
                control.connect(&ep(conn.control_port)).await?;
                let mut iopub = SubSocket::with_options(opts());
                iopub.connect(&ep(conn.iopub_port)).await?;
                iopub.subscribe("").await?;
                Ok::<_, KernelError>((shell, stdin, control, iopub))
            };
            // A connection can be reset while the kernel is still binding
            // its sockets (seen with several kernels starting at once):
            // try again, with new sockets, until the start-up time is up.
            let connect_all = async {
                loop {
                    match connect_once().await {
                        Err(KernelError::Protocol(_)) if Instant::now() < deadline => {
                            tokio::time::sleep(Duration::from_millis(200)).await;
                        }
                        other => return other,
                    }
                }
            };
            let watch = async {
                loop {
                    if let Some(code) = exited(&child) {
                        return code;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            };
            tokio::select! {
                r = connect_all => r,
                code = watch => Err(KernelError::Start(format!("Python exited ({code}): {}", log_tail(&log_path)))),
            }
        });
        let (shell, stdin, control, iopub) = match connected {
            Ok(s) => s,
            Err(e) => return Err(stop(e, &child, &conn)),
        };

        let (tx, rx) = mpsc::unbounded_channel();
        let (shell_tx, shell_rx) = shell.split();
        let (stdin_tx, stdin_rx) = stdin.split();
        let (control_tx, control_rx) = control.split();
        rt.block_on(async {
            spawn_reader(
                shell_rx,
                Channel::Shell,
                signer.clone(),
                tx.clone(),
                refused.clone(),
            );
            spawn_reader(
                stdin_rx,
                Channel::Stdin,
                signer.clone(),
                tx.clone(),
                refused.clone(),
            );
            spawn_reader(
                control_rx,
                Channel::Control,
                signer.clone(),
                tx.clone(),
                refused.clone(),
            );
            spawn_reader(iopub, Channel::IoPub, signer.clone(), tx, refused.clone());
        });

        let mut kernel = Kernel {
            spec,
            rt,
            child,
            session,
            signer,
            conn,
            conn_file,
            shell: AsyncMutex::new(shell_tx),
            stdin: AsyncMutex::new(stdin_tx),
            control: AsyncMutex::new(control_tx),
            inbox: AsyncMutex::new(rx),
            exec_lock: parking_lot::Mutex::new(()),
            refused,
            info: Value::Null,
            _socket_dir: socket_dir,
        };
        match kernel.handshake(deadline) {
            Ok(info) => {
                kernel.info = info;
                // The log is only kept for start-up failures.
                let _ = fs::remove_file(&log_path);
                Ok(kernel)
            }
            Err(e) => {
                let tail = log_tail(&log_path);
                let e = match e {
                    KernelError::Died(code) => {
                        KernelError::Start(format!("Python exited ({code}): {tail}"))
                    }
                    other => other,
                };
                Err(e)
            }
        }
    }

    fn rt(&self) -> &Runtime {
        &self.rt
    }

    /// Ask for kernel_info until it answers on the shell channel and iopub
    /// is known to be subscribed (a status message has arrived).
    fn handshake(&self, deadline: Instant) -> KernelResult<Value> {
        self.rt().block_on(async {
            let mut inbox = self.inbox.lock().await;
            let mut info = None;
            let mut iopub_seen = false;
            while Instant::now() < deadline {
                let req = Message::new(&self.session, "kernel_info_request", json!({}));
                self.send(Channel::Shell, &req).await?;
                let round = Instant::now() + Duration::from_millis(1000);
                while Instant::now() < round {
                    match tokio::time::timeout(Duration::from_millis(100), inbox.recv()).await {
                        Ok(Some((ch, m))) => {
                            if ch == Channel::IoPub {
                                iopub_seen = true;
                            }
                            if ch == Channel::Shell && m.msg_type() == "kernel_info_reply" {
                                info = Some(m.content);
                            }
                        }
                        Ok(None) => return Err(KernelError::Protocol("channels closed".into())),
                        Err(_) => {
                            if let Some(code) = self.exit_status() {
                                return Err(KernelError::Died(code));
                            }
                        }
                    }
                    if let (Some(i), true) = (&info, iopub_seen) {
                        return Ok(i.clone());
                    }
                }
            }
            Err(KernelError::Timeout(format!(
                "after {} s waiting for the kernel to answer",
                self.spec.startup_timeout.as_secs()
            )))
        })
    }

    async fn send(&self, channel: Channel, msg: &Message) -> KernelResult<()> {
        let frames = to_zmq(wire::encode(msg, &self.signer)?)?;
        match channel {
            Channel::Shell => self.shell.lock().await.send(frames).await?,
            Channel::Stdin => self.stdin.lock().await.send(frames).await?,
            Channel::Control => self.control.lock().await.send(frames).await?,
            Channel::IoPub => {
                return Err(KernelError::Protocol("iopub is receive-only".into()));
            }
        }
        Ok(())
    }

    pub fn spec(&self) -> &KernelSpec {
        &self.spec
    }

    /// The kernel's `kernel_info_reply` (language, versions).
    pub fn info(&self) -> &Value {
        &self.info
    }

    /// Messages refused because their signature did not verify.
    pub fn refused_messages(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }

    pub fn pid(&self) -> u32 {
        self.child.lock().id()
    }

    /// The exit status if the process has ended.
    pub fn exit_status(&self) -> Option<String> {
        match self.child.lock().try_wait() {
            Ok(Some(st)) => Some(st.to_string()),
            Ok(None) => None,
            Err(e) => Some(e.to_string()),
        }
    }

    pub fn is_alive(&self) -> bool {
        self.exit_status().is_none()
    }

    /// Run `code` and wait until the kernel is idle again.
    pub fn execute(
        &self,
        code: &str,
        handler: &mut dyn ExecuteHandler,
    ) -> KernelResult<ExecuteOutcome> {
        if let Some(code) = self.exit_status() {
            return Err(KernelError::Died(code));
        }
        let _one_at_a_time = self.exec_lock.lock();
        let started = Instant::now();
        self.rt().block_on(async {
            let req = Message::new(
                &self.session,
                "execute_request",
                json!({
                    "code": code,
                    "silent": false,
                    "store_history": true,
                    "user_expressions": {},
                    "allow_stdin": true,
                    "stop_on_error": true,
                }),
            );
            let id = req.msg_id().to_string();
            let mut inbox = self.inbox.lock().await;
            self.send(Channel::Shell, &req).await?;
            let mut idle = false;
            let mut reply: Option<Value> = None;
            while !(idle && reply.is_some()) {
                let (ch, m) =
                    match tokio::time::timeout(Duration::from_millis(250), inbox.recv()).await {
                        Ok(Some(x)) => x,
                        Ok(None) => return Err(KernelError::Protocol("channels closed".into())),
                        Err(_) => {
                            if let Some(code) = self.exit_status() {
                                return Err(KernelError::Died(code));
                            }
                            continue;
                        }
                    };
                if m.parent_id() != id {
                    continue;
                }
                match (ch, m.msg_type()) {
                    (Channel::IoPub, "status") => {
                        if m.content.get("execution_state").and_then(Value::as_str) == Some("idle")
                        {
                            idle = true;
                        }
                    }
                    (Channel::IoPub, t) => {
                        if let Some(o) = Output::from_message(t, &m.content) {
                            handler.output(o);
                        }
                    }
                    (Channel::Shell, "execute_reply") => reply = Some(m.content),
                    (Channel::Stdin, "input_request") => {
                        let prompt = m
                            .content
                            .get("prompt")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let password = m
                            .content
                            .get("password")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let value = handler.input(prompt, password);
                        let r = Message::reply_to(
                            &m,
                            &self.session,
                            "input_reply",
                            json!({ "value": value }),
                        );
                        self.send(Channel::Stdin, &r).await?;
                    }
                    _ => {}
                }
            }
            let reply = reply.unwrap_or(Value::Null);
            let status = match reply.get("status").and_then(Value::as_str) {
                Some("ok") => ExecStatus::Ok,
                Some("aborted") => ExecStatus::Aborted,
                _ => ExecStatus::Error,
            };
            Ok(ExecuteOutcome {
                status,
                execution_count: reply.get("execution_count").and_then(Value::as_i64),
                elapsed: started.elapsed(),
            })
        })
    }

    /// Interrupt the running cell (`interrupt_request` on the control
    /// channel). ipykernel does not support this message on Windows.
    pub fn interrupt(&self) -> KernelResult<()> {
        if cfg!(windows) {
            return Err(KernelError::Unsupported(
                "interrupting a cell is not available on Windows yet; restart the kernel instead"
                    .into(),
            ));
        }
        if !self.is_alive() {
            return Err(KernelError::NotRunning);
        }
        let req = Message::new(&self.session, "interrupt_request", json!({}));
        self.rt().block_on(self.send(Channel::Control, &req))
    }

    /// Send a heartbeat and wait for the echo.
    pub fn heartbeat(&self, timeout: Duration) -> bool {
        if !self.is_alive() {
            return false;
        }
        let endpoint = self.conn.endpoint(self.conn.hb_port);
        self.rt().block_on(async move {
            let ping = async {
                let mut opts = SocketOptions::default();
                opts.connect_timeout(timeout);
                let mut s = ReqSocket::with_options(opts);
                s.connect(&endpoint).await?;
                s.send(ZmqMessage::from("ping")).await?;
                let back = s.recv().await?;
                Ok::<_, KernelError>(back.get(0).map(|b| b.as_ref() == b"ping").unwrap_or(false))
            };
            matches!(tokio::time::timeout(timeout, ping).await, Ok(Ok(true)))
        })
    }

    /// Ask the kernel to exit, then stop the process if it has not within
    /// `grace`.
    pub fn shutdown(&self, grace: Duration) {
        if self.is_alive() {
            let req = Message::new(&self.session, "shutdown_request", json!({"restart": false}));
            // If the request cannot be sent, the process is stopped below.
            let _ = self.rt().block_on(self.send(Channel::Control, &req));
            let until = Instant::now() + grace;
            while self.is_alive() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.kill();
    }

    fn kill(&self) {
        let mut c = self.child.lock();
        if matches!(c.try_wait(), Ok(None)) {
            // Exiting already is the outcome wanted.
            let _ = c.kill();
        }
        let _ = c.wait();
        let _ = fs::remove_file(&self.conn_file);
        // ipykernel removes its socket files when it exits, not when stopped.
        for f in self.conn.socket_files() {
            let _ = fs::remove_file(f);
        }
    }
}

impl Drop for Kernel {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Texts(String);

    impl ExecuteHandler for Texts {
        fn output(&mut self, output: Output) {
            if let Output::Result { data, .. } = output
                && let Some(t) = data.get("text/plain").and_then(Value::as_str)
            {
                self.0.push_str(t);
            }
        }
        fn input(&mut self, _prompt: &str, _password: bool) -> String {
            String::new()
        }
    }

    fn spec_or_skip(dir: &Path) -> Option<KernelSpec> {
        let python = std::env::var_os("HDS_TEST_PYTHON").filter(|p| !p.is_empty());
        let Some(python) = python else {
            eprintln!("skipped: set HDS_TEST_PYTHON to a Python with ipykernel");
            return None;
        };
        Some(KernelSpec {
            python: PathBuf::from(python),
            cwd: dir.to_path_buf(),
            runtime_dir: dir.join("runtime"),
            env: vec![],
            pythonpath: vec![],
            startup_timeout: Duration::from_secs(60),
            limits: KernelLimits::default(),
        })
    }

    /// C80, the Windows transport: the app no longer picks ports and frees
    /// them for ipykernel to bind (another local user could take one in
    /// between); ipykernel binds free ports itself and the app reads them
    /// back from the connection file.
    #[test]
    fn tcp_kernels_bind_their_own_ports_and_report_them() {
        let dir = tempfile::tempdir().expect("tempdir");
        let Some(spec) = spec_or_skip(dir.path()) else {
            return;
        };
        let k = Kernel::start_with(spec, Transport::Tcp).expect("start");
        assert_eq!(k.conn.transport, "tcp");
        assert!(k.conn.ports().iter().all(|&p| p != 0), "{:?}", k.conn);
        let written: ConnectionInfo =
            serde_json::from_str(&fs::read_to_string(&k.conn_file).expect("connection file"))
                .expect("json");
        assert_eq!(written.ports(), k.conn.ports());
        assert_eq!(written.key, k.conn.key, "the app's key is kept");
        let mut h = Texts(String::new());
        k.execute("6 * 7", &mut h).expect("run");
        assert_eq!(h.0, "42");
        assert!(k.heartbeat(Duration::from_secs(5)));
        k.shutdown(Duration::from_secs(5));
    }

    /// A runtime folder too deep for local socket paths: the sockets go to
    /// a private temporary folder, removed with the kernel.
    #[cfg(unix)]
    #[test]
    fn ipc_kernels_in_a_deep_runtime_folder_still_start() {
        let dir = tempfile::tempdir().expect("tempdir");
        let Some(mut spec) = spec_or_skip(dir.path()) else {
            return;
        };
        spec.runtime_dir = dir.path().join("r".repeat(60)).join("s".repeat(60));
        let k = Kernel::start_with(spec, Transport::Ipc).expect("start");
        let folder = k
            ._socket_dir
            .as_ref()
            .expect("temporary folder")
            .path()
            .to_path_buf();
        assert!(k.conn.ip.starts_with(&*folder.to_string_lossy()));
        let mut h = Texts(String::new());
        k.execute("6 * 7", &mut h).expect("run");
        assert_eq!(h.0, "42");
        k.shutdown(Duration::from_secs(5));
        drop(k);
        assert!(!folder.exists());
    }

    /// A network block needs the Unix-socket transport: it allows no port.
    #[test]
    fn a_network_block_is_refused_with_tcp_channels() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = KernelSpec {
            python: PathBuf::from("python3"),
            cwd: dir.path().to_path_buf(),
            runtime_dir: dir.path().join("runtime"),
            env: vec![],
            pythonpath: vec![],
            startup_timeout: Duration::from_secs(5),
            limits: KernelLimits {
                block_network: true,
                ..Default::default()
            },
        };
        let e = Kernel::start_with(spec, Transport::Tcp)
            .err()
            .expect("refused");
        assert!(e.to_string().contains("cannot enforce"), "{e}");
    }

    #[test]
    fn socket_paths_stay_short_enough() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = "0123456789abcdef0123456789abcdef";
        let (p, tmp) = socket_prefix(dir.path(), id).expect("short");
        assert!(tmp.is_none());
        assert!(p.ends_with("k-0123456789ab"), "{p}");
        let long = dir.path().join("x".repeat(120));
        let (p, tmp) = socket_prefix(&long, id).expect("elsewhere");
        let tmp = tmp.expect("a private temporary folder");
        assert!(p.starts_with(&*tmp.path().to_string_lossy()), "{p}");
        assert!(p.len() + 2 <= MAX_SOCKET_PATH);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(tmp.path()).expect("dir").permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }
}
