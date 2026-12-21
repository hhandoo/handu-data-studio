# ADR-0053: Spark in local mode, from a bundled JRE and Spark

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

D10 plans a bundled Eclipse Temurin JRE 17 and Apache Spark 3.5 in `local[N]` mode. It should start lazily from the notebook SDK (`hds.spark()`) or a Spark activity, with no web UI open to the network, no package downloads, and temporary files in the app's own folders. The bundled Python (ADR-0051) is CPython 3.12. Spark 3.5's Python package imports `distutils`, which Python 3.12 no longer has, so `toPandas()` fails there.

## Decision

1. **Spark 4.2.1 instead of 3.5.** It supports Python 3.12 and Java 17, and its pandas and pyarrow minimums are met by the bundled packages. The JRE stays Temurin 17. This is the one deviation from D10.
2. **Downloaded at packaging time only.** `scripts/package/bundle_spark.sh <bundle> linux-x64` works like this:
   - It downloads the two archives named in `scripts/package/spark-runtime.lock`:
     - Temurin 17.0.21.1+2 from its GitHub release, checked by SHA-256;
     - `spark-4.2.1-bin-hadoop3.tgz` from archive.apache.org, checked by SHA-512.
   - It refuses either archive on a checksum mismatch.
   - It leaves out examples, sample data, SparkR and the YARN and Kubernetes parts.
   - It precompiles pyspark for the bundled Python, so nothing is written into the read-only AppImage.
   - It writes `spark/THIRD_PARTY_SPARK.txt`.

   `scripts/package/linux.sh` runs it after `bundle_python.sh`; `HDS_BUNDLE_SPARK=0` leaves Spark out. The app never downloads anything.
3. **Found, not searched for.**
   - `hds_kernel::SparkRuntime` takes the `jre` and `spark` folders next to the executable, or `HDS_JAVA_HOME` and `HDS_SPARK_HOME` in development.
   - The system's Java and Spark are never used.
   - A kernel learns the folders, and a private scratch folder (`<data>/spark`), from environment variables the app sets.
4. **`hds.spark(cores=None, memory=None)`** starts one local session per kernel. These settings are fixed:
   - `local[N]` master;
   - web UI off;
   - driver bound to 127.0.0.1;
   - `spark.jars.packages` and repositories empty, and the Ivy cache in the scratch folder;
   - temporary files, the SQL warehouse folder and the configuration folder in the scratch folder;
   - session time zone UTC; Arrow transfers on.

   Environment that would redirect Spark or add options to its Java process is removed first: `SPARK_CONF_DIR`, `PYSPARK_SUBMIT_ARGS`, `JAVA_TOOL_OPTIONS`, the Hadoop and YARN configuration folders, and `SPARK_REMOTE`.
5. **Warehouse exchange through Parquet (D11):**
   - `hds.spark_table(name)` reads a warehouse table through the same staged Parquet file `hds.table` uses.
   - `hds.write(spark_df, name)` writes one Parquet file into the stage, and the app loads it in one warehouse transaction.
   - `hds.spark_sql(query, as_pandas=False)` runs Spark SQL.
   - The `%%spark_sql [rows]` cell magic shows up to `rows` rows (1,000).
6. **The Spark activity** (`"type": "spark"`) is the Python script activity (ADR-0039) with `cores`. The same trust, pinning and fingerprint checks apply. Spark is started before the script, so a build without Spark, or a refused start, fails the activity before any of the script runs.
7. **Limits (D14):**
   - **Network block:** while Python is cut off from the network (offline mode or the preference), Spark is refused with a reason. Spark's Python side and its Java process talk over loopback TCP, which the block forbids. Even past the refusal, the operating-system block stops Spark from starting (tested).
   - **Memory limit:** under a memory limit, Spark's Java process inherits it. The heap is set to a quarter of the limit, with small fixed class, code and thread reserves. Below 2,048 MiB Spark is refused, because Java cannot start there.
   - **Processor-time limit:** the processor-time limit also applies to the Java process.

## Consequences

- Linux packages can run Spark offline with no installation.
- Measured cost:
  - the JRE and Spark add 647 MB installed (479 MB as `xz`);
  - starting a session takes about 7.5 s on a 4-vCPU machine (PERFORMANCE_REPORT.md).
- Offline mode and Spark are mutually exclusive on every system. Spark needs loopback ports that the network block closes. Allowing specific ports would open them to any address.
- Not done:
  - job monitoring through Spark's status API (the web UI is off);
  - Spark steps in Data Preparation;
  - Windows and macOS bundles, which need their own JRE and a Windows check without `winutils`.
