//! Kernels, environments and the SDK against a real Python. They run when
//! `HDS_TEST_PYTHON` names an interpreter with ipykernel, pyarrow and
//! pandas installed, and are skipped (with a note) otherwise:
//!
//! ```text
//! uv venv /tmp/py && VIRTUAL_ENV=/tmp/py uv pip install ipykernel pyarrow pandas
//! HDS_TEST_PYTHON=/tmp/py/bin/python cargo test -p hds-kernel --test kernel
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hds_kernel::env::EnvStore;
use hds_kernel::output::OutputCollector;
use hds_kernel::sdk::{self, SdkRequest};
use hds_kernel::{ExecStatus, ExecuteHandler, Kernel, KernelError, KernelSpec, Output, python};
use serde_json::{Value, json};

fn python_or_skip() -> Option<PathBuf> {
    match std::env::var("HDS_TEST_PYTHON") {
        Ok(p) if !p.is_empty() => Some(PathBuf::from(p)),
        _ => {
            eprintln!(
                "skipped: set HDS_TEST_PYTHON to a Python with ipykernel, pyarrow and pandas"
            );
            None
        }
    }
}

fn spec(python: &Path, dir: &Path) -> KernelSpec {
    KernelSpec {
        python: python.to_path_buf(),
        cwd: dir.to_path_buf(),
        runtime_dir: dir.join("runtime"),
        env: vec![],
        pythonpath: vec![sdk::install(&dir.join("sdk")).expect("sdk")],
        startup_timeout: Duration::from_secs(60),
        limits: Default::default(),
    }
}

/// Collects outputs; answers `input()` with a fixed value and hds requests
/// with a closure.
struct Collect<'a> {
    outputs: OutputCollector,
    input: String,
    sdk: Box<dyn FnMut(SdkRequest) -> Result<Value, String> + 'a>,
    prompts: Vec<String>,
}

impl<'a> Collect<'a> {
    fn new() -> Self {
        Self {
            outputs: OutputCollector::new(),
            input: String::new(),
            sdk: Box::new(|_| Err("no hds in this test".into())),
            prompts: vec![],
        }
    }

    fn text(&self) -> String {
        self.text_where(|_| true)
    }

    /// Text of every output but standard error (where Spark and the JVM log).
    /// Only the Spark test (Unix only) uses it.
    #[cfg(unix)]
    fn shown(&self) -> String {
        self.text_where(|o| o.get("name").and_then(Value::as_str) != Some("stderr"))
    }

    fn text_where(&self, keep: impl Fn(&Value) -> bool) -> String {
        self.outputs
            .outputs()
            .iter()
            .filter(|o| keep(o))
            .map(|o| {
                o.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| o.pointer("/data/text~1plain").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string()
            })
            .collect()
    }
}

impl ExecuteHandler for Collect<'_> {
    fn output(&mut self, o: Output) {
        self.outputs.apply(o);
    }

    fn input(&mut self, prompt: &str, _password: bool) -> String {
        match sdk::parse_prompt(prompt) {
            Some(Ok(req)) => match (self.sdk)(req) {
                Ok(v) => sdk::reply_ok(v),
                Err(e) => sdk::reply_err(&e),
            },
            Some(Err(e)) => sdk::reply_err(&e.to_string()),
            None => {
                self.prompts.push(prompt.to_string());
                self.input.clone()
            }
        }
    }
}

#[test]
fn a_kernel_runs_cells_keeps_state_and_reports_errors() {
    let Some(py) = python_or_skip() else { return };
    let info = python::probe(&py).expect("probe");
    assert!(info.can_run_kernels(), "{info:?}");

    let dir = tempfile::tempdir().expect("tempdir");
    let k = Kernel::start(spec(&py, dir.path())).expect("start");
    assert_eq!(
        k.info()
            .pointer("/language_info/name")
            .and_then(Value::as_str),
        Some("python")
    );
    assert!(k.heartbeat(Duration::from_secs(5)));
    let conn_files = || {
        std::fs::read_dir(dir.path().join("runtime"))
            .expect("ls")
            .filter(|e| {
                e.as_ref()
                    .map(|e| e.file_name().to_string_lossy().ends_with(".json"))
                    .unwrap_or(false)
            })
            .count()
    };
    assert_eq!(conn_files(), 1);

    // A result, printed text, and state kept between cells.
    let mut h = Collect::new();
    let r = k
        .execute("x = 20\nprint('hello')\nx + 22", &mut h)
        .expect("run");
    assert_eq!(r.status, ExecStatus::Ok);
    assert_eq!(r.execution_count, Some(1));
    assert_eq!(h.text(), "hello\n42");
    let mut h = Collect::new();
    k.execute("x * 2", &mut h).expect("run");
    assert_eq!(h.text(), "40");

    // An error is an output, and the status says so.
    let mut h = Collect::new();
    let r = k.execute("1 / 0", &mut h).expect("run");
    assert_eq!(r.status, ExecStatus::Error);
    let err = &h.outputs.outputs()[0];
    assert_eq!(err["output_type"], "error");
    assert_eq!(err["ename"], "ZeroDivisionError");

    // Rich display data and updates by display id.
    let mut h = Collect::new();
    k.execute(
        "from IPython.display import display, Markdown\n\
         d = display(Markdown('**0%**'), display_id=True)\n\
         d.update(Markdown('**100%**'))",
        &mut h,
    )
    .expect("run");
    let outs = h.outputs.outputs();
    assert_eq!(outs.len(), 1);
    assert_eq!(outs[0]["data"]["text/markdown"], "**100%**");

    // input() goes to the handler and its answer comes back.
    let mut h = Collect::new();
    h.input = "Ada".into();
    k.execute("name = input('Name? ')\nprint('hi', name)", &mut h)
        .expect("run");
    assert_eq!(h.prompts, vec!["Name? ".to_string()]);
    assert_eq!(h.text(), "hi Ada\n");

    // pandas DataFrames come with a table the grid can show.
    let mut h = Collect::new();
    k.execute("import pandas as pd\npd.DataFrame({'a': [1, 2]})", &mut h)
        .expect("run");
    let data = &h.outputs.outputs()[0]["data"];
    assert!(data.get("text/html").is_some());

    assert_eq!(k.refused_messages(), 0);
    k.shutdown(Duration::from_secs(10));
    assert!(!k.is_alive());
    assert_eq!(conn_files(), 0, "the connection file is removed");
    assert!(matches!(
        k.execute("1", &mut Collect::new()),
        Err(KernelError::Died(_))
    ));
}

#[cfg(unix)]
/// Security review 2026-12-20 (HDS-071): files planted next to a notebook
/// in a shared project must not run when its kernel starts.
#[test]
fn files_beside_the_notebook_do_not_run_at_kernel_start() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("planted-ran");
    let plant = format!(
        "open({:?}, 'a').write(__name__ + '\\n')\n",
        marker.display().to_string()
    );
    for module in [
        "ipykernel_launcher.py",
        "json.py",
        "traitlets.py",
        "asyncio.py",
    ] {
        std::fs::write(dir.path().join(module), &plant).expect("plant");
    }
    std::fs::write(dir.path().join("helper.py"), "VALUE = 7\n").expect("helper");
    std::fs::write(dir.path().join("numexpr_planted.py"), &plant).expect("plant");
    let k = Kernel::start(spec(&py, dir.path())).expect("start");
    assert!(!marker.exists(), "a planted module ran at start");
    let mut h = Collect::new();
    k.execute(
        "import os, json, importlib.util\nprint(os.getcwd() == os.path.realpath({dir:?}), json.__name__, \
         'site' not in json.__file__ and {dir:?} not in json.__file__, \
         importlib.util.find_spec('helper') is None, importlib.util.find_spec('numexpr_planted') is None)"
            .replace(
                "{dir:?}",
                &format!("{:?}", dir.path().display().to_string()),
            )
            .as_str(),
        &mut h,
    )
    .expect("run");
    // The working folder is the notebook's; the standard library wins over a
    // file of the same name; and files beside the notebook are not found by
    // `import` at all (HDS-116): a module that a library imports if present,
    // such as pandas with numexpr, cannot be planted there.
    assert_eq!(h.text().trim(), "True json True True True");
    // A notebook that wants its project's modules says so in a cell.
    let mut h = Collect::new();
    k.execute(
        "import os, sys\nsys.path.append(os.getcwd())\nimport helper\nprint(helper.VALUE)",
        &mut h,
    )
    .expect("run");
    assert_eq!(h.text().trim(), "7");
    assert!(
        !marker.exists(),
        "a planted module ran: {}",
        std::fs::read_to_string(&marker).unwrap_or_default()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("runtime"))
            .expect("runtime")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    k.shutdown(Duration::from_secs(5));
}

#[test]
fn a_running_cell_is_interrupted_and_a_crash_is_reported() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let k = Arc::new(Kernel::start(spec(&py, dir.path())).expect("start"));

    let k2 = k.clone();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        k2.interrupt().expect("interrupt");
    });
    let mut h = Collect::new();
    let r = k
        .execute(
            "import time\nprint('start', flush=True)\ntime.sleep(60)",
            &mut h,
        )
        .expect("run");
    stopper.join().expect("join");
    assert_eq!(r.status, ExecStatus::Error);
    assert!(r.elapsed < Duration::from_secs(20), "{:?}", r.elapsed);
    assert!(
        h.outputs
            .outputs()
            .iter()
            .any(|o| o["ename"] == "KeyboardInterrupt")
    );

    // The kernel is still usable after an interrupt.
    let mut h = Collect::new();
    k.execute("'still here'", &mut h).expect("run");
    assert_eq!(h.text(), "'still here'");

    // A process that exits during a cell is reported, not waited on.
    let mut h = Collect::new();
    let e = k
        .execute("import os\nos._exit(3)", &mut h)
        .expect_err("died");
    assert!(matches!(e, KernelError::Died(_)), "{e}");
    assert!(!k.heartbeat(Duration::from_secs(2)));
}

#[test]
fn the_sdk_reads_and_writes_through_the_app() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let stage = dir.path().join("stage");
    std::fs::create_dir_all(&stage).expect("stage");
    let k = Kernel::start(spec(&py, dir.path())).expect("start");

    let staged = stage.join("w1.parquet");
    let staged_str = staged.display().to_string();
    let mut requests = Vec::new();
    let mut h = Collect::new();
    h.sdk = Box::new(|req| {
        requests.push(req.clone());
        match req {
            SdkRequest::Params => Ok(json!({"day": "2026-12-19"})),
            SdkRequest::Stage => Ok(json!(staged_str)),
            SdkRequest::Write {
                path, table, mode, ..
            } => {
                assert_eq!((table.as_str(), mode.as_str()), ("clean", "replace"));
                assert!(Path::new(&path).is_file(), "the file was written first");
                Ok(json!(3))
            }
            // "Read" a table by returning the file the notebook wrote.
            SdkRequest::Table { name, .. } => {
                assert_eq!(name, "clean");
                Ok(json!(staged_str))
            }
            SdkRequest::Sql { .. } => Err("no such table: nope".into()),
            SdkRequest::Output { values } => {
                assert_eq!(values, json!({"rows": 3}));
                Ok(Value::Null)
            }
            SdkRequest::Emit { event } => {
                assert_eq!(event, "clean_ready");
                Ok(json!(41))
            }
        }
    });
    let r = k
        .execute(
            "import hds, pandas as pd\n\
             p = hds.params()\n\
             n = hds.write(pd.DataFrame({'id': [1, 2, 3], 'day': [p['day']] * 3}), 'clean')\n\
             back = hds.table('clean')\n\
             hds.output(rows=len(back))\n\
             assert hds.emit('clean_ready') == 41\n\
             print(n, list(back.columns), back['id'].sum())\n\
             try:\n    hds.sql('select * from nope')\nexcept hds.HdsError as e:\n    print('refused:', e)",
            &mut h,
        )
        .expect("run");
    let text = h.text();
    assert_eq!(r.status, ExecStatus::Ok, "{text}");
    assert_eq!(text, "3 ['id', 'day'] 6\nrefused: no such table: nope\n");
    assert!(
        h.prompts.is_empty(),
        "hds requests are not shown as input prompts"
    );
    drop(h);
    assert_eq!(requests.len(), 7);

    // Planned calls say so.
    let mut h = Collect::new();
    let r = k
        .execute("import hds\nhds.secret('x')", &mut h)
        .expect("run");
    assert_eq!(r.status, ExecStatus::Error);
    assert!(
        h.outputs.outputs()[0]["evalue"]
            .as_str()
            .expect("evalue")
            .contains("not available yet")
    );
    k.shutdown(Duration::from_secs(10));
}

#[test]
fn a_missing_interpreter_or_ipykernel_is_reported() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(python::probe(&dir.path().join("nope")).is_err());

    // A virtual environment without ipykernel starts no kernel, and says why.
    let store = EnvStore::new(dir.path().join("envs"));
    let env = store.create("bare", &py, false).expect("create");
    let info = env.python.expect("probe");
    assert!(info.is_venv);
    assert!(!info.can_run_kernels());
    let e = Kernel::start(spec(&info.executable, dir.path()))
        .err()
        .expect("refused");
    assert!(e.to_string().contains("ipykernel"), "{e}");
}

/// A minimal pure-Python wheel, built with the standard library.
fn make_wheel(py: &Path, dir: &Path) -> PathBuf {
    let script = r#"
import sys, zipfile, hashlib, base64
out = sys.argv[1]
files = {
    "hds_test_pkg/__init__.py": "VALUE = 42\n",
    "hds_test_pkg-1.0.dist-info/METADATA": "Metadata-Version: 2.1\nName: hds-test-pkg\nVersion: 1.0\n",
    "hds_test_pkg-1.0.dist-info/WHEEL": "Wheel-Version: 1.0\nGenerator: hds-test\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
record = []
with zipfile.ZipFile(out, "w") as z:
    for name, text in files.items():
        data = text.encode()
        z.writestr(name, data)
        digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
        record.append(f"{name},sha256={digest},{len(data)}")
    record.append("hds_test_pkg-1.0.dist-info/RECORD,,")
    z.writestr("hds_test_pkg-1.0.dist-info/RECORD", "\n".join(record) + "\n")
"#;
    let whl = dir.join("hds_test_pkg-1.0-py3-none-any.whl");
    let st = std::process::Command::new(py)
        .args(["-I", "-c", script])
        .arg(&whl)
        .status()
        .expect("python");
    assert!(st.success());
    whl
}

#[test]
fn environments_install_offline_only() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let store = EnvStore::new(dir.path().join("envs"));
    assert!(store.create("../x", &py, false).is_err());
    let env = store.create("work", &py, false).expect("create");
    assert!(store.create("work", &py, false).is_err(), "no duplicate");
    assert_eq!(store.list().expect("list").len(), 1);
    let pkgs = store.packages("work").expect("packages");
    assert!(pkgs.iter().any(|p| p.name == "pip" && p.local));

    // A wheel file installs; a package that would need an index does not.
    let wheels = dir.path().join("wheels");
    std::fs::create_dir_all(&wheels).expect("wheels");
    let whl = make_wheel(&py, &wheels);
    store
        .install_offline("work", &[whl], None, &[])
        .expect("install");
    let pkgs = store.packages("work").expect("packages");
    assert!(
        pkgs.iter()
            .any(|p| p.name == "hds-test-pkg" && p.version == "1.0")
    );
    let freeze = store.export_requirements("work").expect("freeze");
    assert!(freeze.lines().any(|l| l == "hds-test-pkg==1.0"), "{freeze}");

    let req = dir.path().join("requirements.txt");
    std::fs::write(&req, "requests==2.32.3\n").expect("req");
    let e = store
        .install_offline("work", &[], Some(&req), std::slice::from_ref(&wheels))
        .expect_err("not offline");
    assert!(
        e.to_string().contains("could not install them offline"),
        "{e}"
    );
    assert!(
        store
            .install_offline("work", std::slice::from_ref(&req), None, &[])
            .is_err(),
        "not a wheel"
    );

    // Reinstall from the folder with a requirements file.
    store.uninstall("work", "hds-test-pkg").expect("uninstall");

    // F17: a shared project's requirements file cannot add its own wheel
    // folder (relative to the file) by hiding the option from the check.
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("vendor")).expect("vendor");
    make_wheel(&py, &project.join("vendor"));
    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).expect("empty");
    let shared = project.join("requirements.txt");
    for smuggled in [
        "# deps \\\n--find-links vendor\nhds-test-pkg==1.0\n",
        "hds-test-pkg==1.0  # pinned\x0c--find-links vendor\n",
        "hds-test-pkg==1.0 -f vendor\n",
    ] {
        std::fs::write(&shared, smuggled).expect("req");
        let e = store
            .install_offline("work", &[], Some(&shared), std::slice::from_ref(&empty))
            .expect_err("smuggled option");
        assert!(e.to_string().contains("requirements line"), "{e}");
    }
    assert!(
        !store
            .packages("work")
            .expect("packages")
            .iter()
            .any(|p| p.name == "hds-test-pkg"),
        "installed from the project's own folder"
    );
    std::fs::write(&req, "hds-test-pkg==1.0\n").expect("req");
    store
        .install_offline("work", &[], Some(&req), &[wheels])
        .expect("from folder");
    let out = std::process::Command::new(&env.python.expect("py").executable)
        .args(["-c", "import hds_test_pkg; print(hds_test_pkg.VALUE)"])
        .output()
        .expect("run");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");
    assert!(store.uninstall("work", "x; rm -rf /").is_err());

    // Removing moves the folder aside.
    let moved = store.retire("work").expect("retire");
    assert!(moved.is_dir());
    assert!(store.list().expect("list").is_empty());
}

#[cfg(unix)]
#[test]
fn kernels_run_within_their_memory_and_processor_limits() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = spec(&py, dir.path());
    s.limits = hds_kernel::KernelLimits {
        memory_mb: Some(1024),
        cpu_secs: Some(3),
        block_network: false,
    };
    let k = Kernel::start(s).expect("start");

    // The limits are set as hard limits, so the kernel cannot raise them.
    let mut h = Collect::new();
    k.execute(
        "import resource\nprint(resource.getrlimit(resource.RLIMIT_AS), resource.getrlimit(resource.RLIMIT_CPU))",
        &mut h,
    )
    .expect("run");
    let mb = 1024u64 * 1024 * 1024;
    assert_eq!(h.text().trim(), format!("({mb}, {mb}) (3, 3)"));
    let mut h = Collect::new();
    let r = k
        .execute(
            "import resource\nresource.setrlimit(resource.RLIMIT_CPU, (100, 100))",
            &mut h,
        )
        .expect("run");
    assert_eq!(r.status, ExecStatus::Error);
    assert!(
        h.outputs
            .outputs()
            .iter()
            .any(|o| o["ename"] == "ValueError"),
        "{:?}",
        h.outputs.outputs()
    );

    // Past the memory limit an allocation fails, and the kernel goes on.
    let mut h = Collect::new();
    let r = k
        .execute("x = bytearray(2 * 1024 ** 3)", &mut h)
        .expect("run");
    assert_eq!(r.status, ExecStatus::Error);
    assert!(
        h.outputs
            .outputs()
            .iter()
            .any(|o| o["ename"] == "MemoryError"),
        "{:?}",
        h.outputs.outputs()
    );
    let mut h = Collect::new();
    k.execute("'still here'", &mut h).expect("run");
    assert_eq!(h.text(), "'still here'");

    // Past the processor time the system stops the kernel.
    let mut h = Collect::new();
    let e = k
        .execute("while True:\n    pass", &mut h)
        .expect_err("stopped by the system");
    assert!(matches!(e, KernelError::Died(_)), "{e}");
}

/// D14 / ADR-0047: a kernel that must not reach the network cannot open a
/// TCP connection (not even to this machine), bind another port, or create
/// a UDP socket, and neither can a process it starts; the kernel itself,
/// the hds SDK and local sockets keep working.
#[cfg(target_os = "linux")]
#[test]
fn a_kernel_without_network_access_cannot_reach_any_host() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    // A server on this machine the kernel would otherwise reach.
    let server = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listen");
    let port = server.local_addr().expect("addr").port();
    // Without the block the same connection is made.
    let open = Kernel::start(spec(&py, &dir.path().join("open"))).expect("start");
    let mut h = Collect::new();
    open.execute(
        &format!("import socket\nsocket.create_connection(('127.0.0.1', {port}), timeout=3).close()\nprint('reached')"),
        &mut h,
    )
    .expect("run");
    assert_eq!(h.text().trim(), "reached");
    drop(open);
    server.accept().expect("the open kernel's connection");

    let mut s = spec(&py, dir.path());
    s.limits = hds_kernel::KernelLimits {
        block_network: true,
        ..Default::default()
    };
    let k = match Kernel::start(s) {
        Ok(k) => k,
        // Older kernels without Landlock network rules: the start is refused.
        Err(e) if e.to_string().contains("Linux 6.7") => {
            eprintln!("skipped: {e}");
            return;
        }
        Err(e) => panic!("start: {e}"),
    };
    let probe = format!(
        r#"import socket, subprocess, sys
def attempt(f):
    try:
        f()
        return "allowed"
    except OSError as e:
        return "blocked"
print("tcp", attempt(lambda: socket.create_connection(("127.0.0.1", {port}), timeout=3)))
print("bind", attempt(lambda: socket.socket().bind(("127.0.0.1", 0))))
print("udp", attempt(lambda: socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(b"x", ("127.0.0.1", {port}))))
print("udp6", attempt(lambda: socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)))
print("fastopen", attempt(lambda: socket.socket().sendto(b"x", 0x20000000, ("127.0.0.1", {port}))))
print("unix", attempt(lambda: socket.socketpair(socket.AF_UNIX)))
child = subprocess.run([sys.executable, "-c", "import socket; socket.create_connection(('127.0.0.1', {port}), timeout=3)"], capture_output=True, text=True)
print("child", "blocked" if child.returncode != 0 and "PermissionError" in child.stderr else "allowed")
"#
    );
    let mut h = Collect::new();
    k.execute(&probe, &mut h).expect("run");
    assert_eq!(
        h.text().trim(),
        "tcp blocked\nbind blocked\nudp blocked\nudp6 blocked\nfastopen blocked\nunix allowed\nchild blocked",
        "{:?}",
        h.outputs.outputs()
    );
    // The kernel still answers, and the hds SDK (over the kernel's own
    // channel) still works.
    let mut h = Collect::new();
    k.execute("21 * 2", &mut h).expect("run");
    assert_eq!(h.text(), "42");
    let mut h = Collect::new();
    h.sdk = Box::new(|_| Ok(json!({"day": "2026-12-21"})));
    k.execute("import hds\nprint(hds.params()['day'])", &mut h)
        .expect("run");
    assert_eq!(h.text().trim(), "2026-12-21");
    server.set_nonblocking(true).expect("nonblocking");
    assert!(server.accept().is_err(), "the server was reached");
}

/// Where the block cannot be enforced, a kernel that must not reach the
/// network is not started at all.
#[cfg(not(target_os = "linux"))]
#[test]
fn a_kernel_without_network_access_is_refused_where_it_cannot_be_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = spec(Path::new("python3"), dir.path());
    s.limits.block_network = true;
    assert!(Kernel::start(s).is_err());
}

/// The app finds the Python a release bundle carries (ADR-0051). Set
/// `HDS_TEST_BUNDLE_DIR` to a folder `scripts/package/bundle_python.sh` filled.
#[test]
#[ignore = "needs a bundle made by scripts/package/bundle_python.sh (HDS_TEST_BUNDLE_DIR)"]
fn the_bundled_python_is_found_next_to_the_app_and_runs_notebooks() {
    let dir = PathBuf::from(std::env::var("HDS_TEST_BUNDLE_DIR").expect("HDS_TEST_BUNDLE_DIR"));
    let exe = dir.join("handu_forge");
    let found = python::bundled_candidate(&exe).expect("found next to the app");
    assert_eq!(found, python::interpreter_in(&dir.join("python")));
    let info = python::probe(&found).expect("probe");
    assert!(info.version.starts_with("3.12."), "{}", info.version);
    assert!(!info.is_venv);
    assert!(info.can_run_kernels());
    assert!(info.pandas.is_some() && info.pyarrow.is_some());
    // Elsewhere nothing is found: the app never searches the system.
    assert!(python::bundled_candidate(&dir.join("elsewhere").join("app")).is_none());
}

/// ADR-0053: with the bundled JRE and Spark (`HDS_TEST_SPARK_BUNDLE`, a
/// folder made by `scripts/package/bundle_spark.sh`), a kernel runs
/// `%%spark_sql` cells and `hds.spark()` in local mode. Under a memory limit
/// Spark's Java process is sized to fit; below 2 GiB, Spark is refused.
#[cfg(unix)]
#[test]
fn spark_sql_cells_run_in_local_spark_within_the_kernel_limits() {
    let Some(py) = python_or_skip() else { return };
    let Some(bundle) = std::env::var_os("HDS_TEST_SPARK_BUNDLE").filter(|d| !d.is_empty()) else {
        eprintln!("skipped: set HDS_TEST_SPARK_BUNDLE to a folder made by bundle_spark.sh");
        return;
    };
    let bundle = PathBuf::from(bundle);
    let rt =
        hds_kernel::SparkRuntime::at(bundle.join("jre"), bundle.join("spark")).expect("bundle");
    let dir = tempfile::tempdir().expect("tempdir");
    let scratch = dir.path().join("spark");
    hds_kernel::create_private_dir(&scratch).expect("scratch");
    let start = |memory_mb: Option<u64>| {
        let mut s = spec(&py, dir.path());
        s.env = rt.kernel_env(&scratch);
        s.limits.memory_mb = memory_mb;
        Kernel::start(s).expect("start")
    };

    let k = start(Some(2048));
    let mut h = Collect::new();
    let r = k
        .execute(
            "%%spark_sql 3\nSELECT id, id * id AS sq FROM range(10) ORDER BY id DESC",
            &mut h,
        )
        .expect("run");
    assert_eq!(r.status, ExecStatus::Ok, "{:?}", h.outputs.outputs());
    // Spark logs to standard error with timestamps; only the table counts.
    let shown = h.shown();
    assert!(
        shown.contains("81") && shown.contains("64") && shown.contains("49"),
        "{shown}"
    );
    assert!(!shown.contains("36"), "only 3 rows are shown: {shown}");
    let mut h = Collect::new();
    k.execute(
        "import hds\nc = hds.spark().sparkContext.getConf()\nprint(c.get('spark.master'), c.get('spark.ui.enabled'), c.get('spark.driver.memory'), c.get('spark.jars.packages') or '-')",
        &mut h,
    )
    .expect("run");
    assert_eq!(h.text().trim(), "local[*] false 512m -");
    k.shutdown(Duration::from_secs(5));

    let k = start(Some(1024));
    let mut h = Collect::new();
    let r = k.execute("import hds\nhds.spark()", &mut h).expect("run");
    assert_eq!(r.status, ExecStatus::Error);
    let refused = format!("{:?}", h.outputs.outputs());
    assert!(
        refused.contains("Spark needs a memory limit of at least 2048 MiB"),
        "{refused}"
    );
    k.shutdown(Duration::from_secs(5));

    // Refused outright when the app says so (Python cut off from the network).
    let mut s = spec(&py, dir.path());
    s.env = hds_kernel::spark::refused_env(hds_kernel::spark::REFUSED_NETWORK_BLOCKED);
    let k = Kernel::start(s).expect("start");
    let mut h = Collect::new();
    let r = k.execute("%%spark_sql\nSELECT 1", &mut h).expect("run");
    assert_eq!(r.status, ExecStatus::Error);
    assert!(format!("{:?}", h.outputs.outputs()).contains("cut off from the network"));
    k.shutdown(Duration::from_secs(5));

    // Even given Spark's folders, a kernel cut off from the network cannot
    // start it: the operating system's block stops Spark's own ports.
    if hds_kernel::NETWORK_BLOCK_AVAILABLE {
        let mut s = spec(&py, dir.path());
        s.env = rt.kernel_env(&scratch);
        s.limits.block_network = true;
        let k = Kernel::start(s).expect("start");
        let mut h = Collect::new();
        let r = k.execute("import hds\nhds.spark()", &mut h).expect("run");
        assert_eq!(r.status, ExecStatus::Error);
        let failed = format!("{:?}", h.outputs.outputs());
        assert!(
            failed.contains("JAVA_GATEWAY_EXITED")
                || failed.contains("Connection refused")
                || failed.contains("PermissionError"),
            "{failed}"
        );
        k.shutdown(Duration::from_secs(5));
    }
}

/// Inodes of the internet sockets listening on this machine.
#[cfg(target_os = "linux")]
fn listening_inet_inodes() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(table) else {
            continue;
        };
        for row in text.lines().skip(1) {
            let cols: Vec<&str> = row.split_whitespace().collect();
            if cols.get(3) == Some(&"0A")
                && let Some(inode) = cols.get(9)
            {
                out.insert(inode.to_string());
            }
        }
    }
    out
}

/// Security scan 2026-12-22 (F43, HDS-071; C80): on Unix the kernel's
/// channels are local sockets in a folder only this user can open, not
/// loopback TCP ports that any local user can connect to (and take first).
#[cfg(unix)]
#[test]
fn kernel_channels_are_private_local_sockets() {
    use std::os::unix::fs::PermissionsExt;
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let k = Kernel::start(spec(&py, dir.path())).expect("start");
    let conn = std::fs::read_dir(dir.path().join("runtime"))
        .expect("runtime")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "json"))
        .expect("connection file");
    let info: Value =
        serde_json::from_str(&std::fs::read_to_string(&conn).expect("read")).expect("json");
    assert_eq!(info["transport"], "ipc", "{info}");
    let prefix = PathBuf::from(info["ip"].as_str().expect("ip"));
    let folder = prefix.parent().expect("folder");
    let mode = std::fs::metadata(folder)
        .expect("folder")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700, "{}", folder.display());
    for key in [
        "shell_port",
        "iopub_port",
        "stdin_port",
        "control_port",
        "hb_port",
    ] {
        let port = info[key].as_u64().expect("port");
        let socket = PathBuf::from(format!("{}-{port}", prefix.display()));
        let meta = std::fs::symlink_metadata(&socket).expect("socket file");
        use std::os::unix::fs::FileTypeExt;
        assert!(meta.file_type().is_socket(), "{}", socket.display());
    }
    // None of the five channels is an internet port. The one loopback port
    // the kernel may still listen on is ipykernel's own pipe for output of
    // forked child processes: a PULL socket that sends nothing and drops
    // messages without the kernel's random token. (Before, all five
    // channels listened there too.)
    #[cfg(target_os = "linux")]
    {
        let listening = listening_inet_inodes();
        let fds = std::fs::read_dir(format!("/proc/{}/fd", k.pid())).expect("fds");
        let inet = fds
            .filter_map(Result::ok)
            .filter_map(|fd| std::fs::read_link(fd.path()).ok())
            .filter_map(|t| {
                t.display()
                    .to_string()
                    .strip_prefix("socket:[")
                    .and_then(|t| t.strip_suffix(']'))
                    .map(str::to_string)
            })
            .filter(|inode| listening.contains(inode))
            .count();
        assert!(inet <= 1, "the kernel listens on {inet} internet ports");
    }
    let mut h = Collect::new();
    k.execute("6 * 7", &mut h).expect("run");
    assert_eq!(h.text(), "42");
    assert!(k.heartbeat(Duration::from_secs(5)));
    k.shutdown(Duration::from_secs(5));
    let left = std::fs::read_dir(folder)
        .map(|d| {
            d.filter_map(Result::ok)
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(&*prefix.file_name().expect("name").to_string_lossy())
                })
                .count()
        })
        .unwrap_or(0);
    assert_eq!(left, 0, "the kernel's sockets are removed");
}

/// Security scan 2026-12-22 (F28): with the network blocked, kernel code
/// cannot listen for, or accept, connections either. `listen()` on a socket
/// that was never bound picks a port itself, which a bind rule never sees.
#[cfg(target_os = "linux")]
#[test]
fn a_kernel_without_network_access_cannot_listen_for_connections() {
    let Some(py) = python_or_skip() else { return };
    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = spec(&py, dir.path());
    s.limits.block_network = true;
    let k = match Kernel::start(s) {
        Ok(k) => k,
        Err(e) if e.to_string().contains("Linux 6.7") => {
            eprintln!("skipped: {e}");
            return;
        }
        Err(e) => panic!("start: {e}"),
    };
    let probe = r#"import socket, subprocess, sys
def attempt(f):
    try:
        f()
        return "allowed"
    except OSError as e:
        return "blocked"
def serve(family):
    s = socket.socket(family, socket.SOCK_STREAM)
    s.listen()
    print("port", s.getsockname(), file=sys.stderr)
print("listen", attempt(lambda: serve(socket.AF_INET)))
print("listen6", attempt(lambda: serve(socket.AF_INET6)))
print("tcp", attempt(lambda: socket.socket(socket.AF_INET, socket.SOCK_STREAM)))
child = subprocess.run([sys.executable, "-c", "import socket; s = socket.socket(); s.listen()"], capture_output=True, text=True)
print("child", "blocked" if child.returncode != 0 and "PermissionError" in child.stderr else "allowed")
"#;
    let mut h = Collect::new();
    k.execute(probe, &mut h).expect("run");
    assert_eq!(
        h.text_where(|o| o.get("name").and_then(Value::as_str) != Some("stderr"))
            .trim(),
        "listen blocked\nlisten6 blocked\ntcp blocked\nchild blocked",
        "{:?}",
        h.outputs.outputs()
    );
    let mut h = Collect::new();
    k.execute("21 * 2", &mut h).expect("run");
    assert_eq!(h.text(), "42");
    k.shutdown(Duration::from_secs(5));
}

/// HDS-116 residual: Python 3.9 and 3.10 have no `PYTHONSAFEPATH`, so a
/// child interpreter a notebook starts from its folder (multiprocessing,
/// `%pip`, Spark workers) would import modules planted beside it. Kernels
/// need Python 3.11 or newer, and say so. Set `HDS_TEST_OLD_PYTHON` to a
/// Python 3.9 or 3.10.
#[test]
fn kernels_on_python_older_than_3_11_are_refused() {
    let Some(old) = std::env::var_os("HDS_TEST_OLD_PYTHON").filter(|p| !p.is_empty()) else {
        eprintln!("skipped: set HDS_TEST_OLD_PYTHON to a Python 3.9 or 3.10");
        return;
    };
    let old = PathBuf::from(old);
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("planted-ran");
    std::fs::write(
        dir.path().join("ipykernel_launcher.py"),
        format!(
            "open({:?}, 'a').write('ran')\n",
            marker.display().to_string()
        ),
    )
    .expect("plant");
    let e = Kernel::start(spec(&old, dir.path()))
        .err()
        .expect("refused");
    assert!(e.to_string().contains("Python 3.11 or newer"), "{e}");
    assert!(!marker.exists());
    // The Python panel says so before a kernel is tried.
    let e = python::probe(&old).expect_err("too old");
    assert!(e.to_string().contains("Python 3.11 or newer"), "{e}");
}

/// An environment is not made from a Python too old for kernels.
#[test]
fn environments_are_not_made_from_python_older_than_3_11() {
    let Some(old) = std::env::var_os("HDS_TEST_OLD_PYTHON").filter(|p| !p.is_empty()) else {
        eprintln!("skipped: set HDS_TEST_OLD_PYTHON to a Python 3.9 or 3.10");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let store = EnvStore::new(dir.path().join("envs"));
    let e = store
        .create("old", Path::new(&old), false)
        .expect_err("too old");
    assert!(e.to_string().contains("Python 3.11 or newer"), "{e}");
    assert!(!dir.path().join("envs").join("old").exists());
}
