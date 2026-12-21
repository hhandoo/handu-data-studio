//! Finding the bundled JRE and Apache Spark (ADR-0053, D10) and handing
//! them to a kernel. The app never searches the system for Java or Spark:
//! it uses the `jre` and `spark` folders next to its executable, which the
//! release packages carry (`scripts/package/bundle_spark.sh`), or, for
//! development, the folders named by `HDS_SPARK_HOME` and `HDS_JAVA_HOME`.
//!
//! A kernel learns where they are from environment variables that the `hds`
//! SDK reads in `hds.spark()`. It starts Spark in local mode only, with its
//! scratch files in the app's data folder.

use std::path::{Path, PathBuf};

/// Why Spark is refused while Python is cut off from the network.
pub const REFUSED_NETWORK_BLOCKED: &str = "Spark cannot run while Python is cut off from the network \
(offline mode, or Block network access for Python in Notebooks > Python): the Python side of Spark \
and its Java process talk to each other through network ports of this computer";

/// A JRE and a Spark distribution that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SparkRuntime {
    /// The JRE folder (`bin/java` inside).
    pub java_home: PathBuf,
    /// The Spark folder (`python/pyspark` and `jars` inside).
    pub spark_home: PathBuf,
}

fn java_in(home: &Path) -> PathBuf {
    home.join("bin")
        .join(if cfg!(windows) { "java.exe" } else { "java" })
}

impl SparkRuntime {
    /// `java_home` and `spark_home`, if they hold a Java and a Spark with
    /// its Python package.
    pub fn at(java_home: PathBuf, spark_home: PathBuf) -> Option<Self> {
        let ok = java_in(&java_home).is_file()
            && spark_home.join("python").join("pyspark").is_dir()
            && spark_home.join("jars").is_dir();
        ok.then_some(Self {
            java_home,
            spark_home,
        })
    }

    /// The JRE and Spark bundled next to the executable `exe`.
    pub fn bundled(exe: &Path) -> Option<Self> {
        let dir = exe.parent()?;
        Self::at(dir.join("jre"), dir.join("spark"))
    }

    /// `HDS_JAVA_HOME` and `HDS_SPARK_HOME`, for development builds.
    pub fn from_env() -> Option<Self> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Self::at(var("HDS_JAVA_HOME")?, var("HDS_SPARK_HOME")?)
    }

    /// The bundled runtime, else the development one.
    pub fn find(exe: Option<&Path>) -> Option<Self> {
        exe.and_then(Self::bundled).or_else(Self::from_env)
    }

    /// The environment variables that let `hds.spark()` start Spark, with
    /// its scratch files (temporary files, the empty package cache) in
    /// `scratch`, a private folder of the app.
    pub fn kernel_env(&self, scratch: &Path) -> Vec<(String, String)> {
        vec![
            ("HDS_JAVA_HOME".into(), self.java_home.display().to_string()),
            (
                "HDS_SPARK_HOME".into(),
                self.spark_home.display().to_string(),
            ),
            ("HDS_SPARK_SCRATCH".into(), scratch.display().to_string()),
        ]
    }
}

/// The environment that makes `hds.spark()` refuse with `reason`.
pub fn refused_env(reason: &str) -> Vec<(String, String)> {
    vec![("HDS_SPARK_REFUSED".into(), reason.to_string())]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(dir: &Path) {
        std::fs::create_dir_all(dir.join("jre/bin")).expect("jre");
        std::fs::write(java_in(&dir.join("jre")), b"").expect("java");
        std::fs::create_dir_all(dir.join("spark/python/pyspark")).expect("pyspark");
        std::fs::create_dir_all(dir.join("spark/jars")).expect("jars");
    }

    #[test]
    fn the_bundled_runtime_is_found_next_to_the_app_only() {
        let dir = tempfile::tempdir().expect("tmp");
        assert!(SparkRuntime::bundled(&dir.path().join("app")).is_none());
        fake(dir.path());
        let rt = SparkRuntime::bundled(&dir.path().join("app")).expect("found");
        assert_eq!(rt.spark_home, dir.path().join("spark"));
        assert_eq!(rt.java_home, dir.path().join("jre"));
        assert!(SparkRuntime::bundled(&dir.path().join("elsewhere/app")).is_none());
        std::fs::remove_dir_all(dir.path().join("spark/jars")).expect("rm");
        assert!(SparkRuntime::bundled(&dir.path().join("app")).is_none());
    }

    #[test]
    fn the_kernel_learns_where_spark_is_or_why_it_is_refused() {
        let rt = SparkRuntime {
            java_home: "/j".into(),
            spark_home: "/s".into(),
        };
        let env = rt.kernel_env(Path::new("/scratch"));
        assert!(env.contains(&("HDS_SPARK_HOME".into(), "/s".into())));
        assert!(env.contains(&("HDS_SPARK_SCRATCH".into(), "/scratch".into())));
        let refused = refused_env(REFUSED_NETWORK_BLOCKED);
        assert_eq!(refused[0].0, "HDS_SPARK_REFUSED");
    }
}
