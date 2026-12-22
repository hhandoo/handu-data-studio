//! `hds-runtime`: the background runtime of handuFORGE.
//!
//! ```text
//! hds-runtime run [--data-dir D --log-dir L --cache-dir C]
//! hds-runtime status [--data-dir D]
//! hds-runtime stop [--drain] [--data-dir D]
//! hds-runtime raise-event NAME [--data-dir D]
//! hds-runtime --version
//! ```
//!
//! Without folders, the app's default folders are used. The app writes all
//! three into the systemd unit it installs.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hds_core::AppPaths;
use hds_service::{Client, IpcError, RuntimeDir};

const USAGE: &str = "usage: hds-runtime run|status|stop [--drain]|raise-event NAME [--data-dir D --log-dir L --cache-dir C]";

struct Args {
    command: String,
    /// The event name of `raise-event`.
    name: Option<String>,
    /// `stop --drain`: let runs in progress end first.
    drain: bool,
    data: Option<PathBuf>,
    log: Option<PathBuf>,
    cache: Option<PathBuf>,
}

fn parse() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let command = it.next().ok_or(USAGE)?;
    let name = if command == "raise-event" {
        Some(it.next().ok_or("raise-event needs the event's name")?)
    } else {
        None
    };
    let mut args = Args {
        command,
        name,
        drain: false,
        data: None,
        log: None,
        cache: None,
    };
    while let Some(flag) = it.next() {
        if flag == "--drain" && args.command == "stop" {
            args.drain = true;
            continue;
        }
        let value = it
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| format!("{flag} needs a folder"))?;
        match flag.as_str() {
            "--data-dir" => args.data = Some(value),
            "--log-dir" => args.log = Some(value),
            "--cache-dir" => args.cache = Some(value),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    Ok(args)
}

fn paths(args: &Args) -> Result<AppPaths, String> {
    match (&args.data, &args.log, &args.cache) {
        (Some(d), Some(l), Some(c)) => Ok(AppPaths {
            data_dir: d.clone(),
            log_dir: l.clone(),
            cache_dir: c.clone(),
        }),
        (Some(d), None, None) if args.command != "run" => Ok(AppPaths {
            data_dir: d.clone(),
            log_dir: d.join("logs"),
            cache_dir: d.join("cache"),
        }),
        (None, None, None) => AppPaths::resolve().map_err(|e| e.to_string()),
        _ => Err("give --data-dir, --log-dir and --cache-dir together".into()),
    }
}

fn client(p: &AppPaths) -> Client {
    Client::new(RuntimeDir::new(&p.data_dir))
}

fn main() -> ExitCode {
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if args.command == "--version" {
        println!("hds-runtime {}", hds_core::APP_VERSION);
        return ExitCode::SUCCESS;
    }
    let p = match paths(&args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match args.command.as_str() {
        "run" => run(&p),
        "status" => match client(&p).call("status", serde_json::Value::Null) {
            Ok(v) => {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                ExitCode::SUCCESS
            }
            Err(IpcError::NotRunning) => {
                println!("not running");
                ExitCode::from(3)
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        "stop" => match client(&p).call("shutdown", serde_json::json!({ "drain": args.drain })) {
            Ok(_) | Err(IpcError::NotRunning) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        "raise-event" => {
            let name = args.name.as_deref().unwrap_or_default();
            match hds_service::events::raise_from_cli(&p, name) {
                Ok((id, woke)) => {
                    println!(
                        "event {name} raised (#{id}){}",
                        if woke {
                            ""
                        } else {
                            "; the background runtime is not running, so the app starts its triggers when it runs"
                        }
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        other => {
            eprintln!("unknown command {other}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run(p: &AppPaths) -> ExitCode {
    if let Err(e) = hds_core::logging::init_named_file_logging(&p.log_dir, "hds-runtime") {
        eprintln!("local logging unavailable: {e}");
    }
    let stop = Arc::new(AtomicBool::new(false));
    // SIGTERM (systemd stopping the unit, a package upgrade) drains: runs in
    // progress may end first. SIGINT stops at once.
    let drain = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        if let Err(e) = signal_hook::flag::register(signal, stop.clone()) {
            eprintln!("could not watch for signal {signal}: {e}");
        }
    }
    // Set by SIGTERM only, not by `stop --drain` (which the daemon also
    // drains for): a stop the user asked for must not bring it back.
    let terminated = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for flag in [&drain, &terminated] {
        if let Err(e) = signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(flag))
        {
            eprintln!("could not watch for signal SIGTERM: {e}");
        }
    }
    match hds_service::daemon::run_with(
        p,
        Arc::new(hds_credentials::OsVault::default()),
        stop,
        drain,
    ) {
        // Stopped by SIGTERM: a distinct status, so systemd can tell a stop
        // it asked for from one a package upgrade asked for (see the unit).
        Ok(()) if terminated.load(Ordering::SeqCst) => {
            ExitCode::from(hds_service::systemd::EXIT_TERMINATED)
        }
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("background runtime stopped: {e:#}");
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}
