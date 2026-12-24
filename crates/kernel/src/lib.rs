//! Python for notebooks (ADR-0025): interpreter discovery, offline
//! virtual environments, Jupyter kernels over ZeroMQ (private Unix
//! sockets, or loopback TCP on Windows) with
//! signed messages, cell outputs, `.ipynb` files, notebook trust, the
//! `hds` Python SDK, and the bundled JRE and Spark (ADR-0053).

pub mod bundle;
pub mod env;
pub mod error;
pub mod kernel;
pub mod notebook;
pub mod output;
mod process;
pub mod python;
pub mod sdk;
pub mod spark;
pub mod trust;
pub mod wire;

pub use env::{EnvInfo, EnvStore, Package};
pub use error::{KernelError, KernelResult};
pub use kernel::{
    ExecStatus, ExecuteHandler, ExecuteOutcome, Kernel, KernelLimits, KernelSpec, LIMITS_ENFORCED,
    NETWORK_BLOCK_AVAILABLE, create_private_dir,
};
pub use notebook::{Cell, CellType, Notebook};
pub use output::{Output, OutputCollector};
pub use python::PythonInfo;
pub use sdk::SdkRequest;
pub use spark::SparkRuntime;
pub use trust::TrustStore;
