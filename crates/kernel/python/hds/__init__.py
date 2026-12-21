"""handu Data Studio notebook SDK.

Talks to the app through the kernel's input channel: each call sends one
request and waits for the answer. Data moves as Parquet files in the app's
staging folder, so pyarrow is needed for tables (pandas is optional).

    import hds
    df = hds.table("orders")                 # a warehouse table
    df = hds.sql("SELECT * FROM orders")     # a query in the warehouse
    hds.write(df, "orders_clean")            # replace (or mode="append")
    hds.params()                             # the notebook's parameters
    hds.output(rows=len(df))                 # values for a pipeline run
    hds.emit("orders_ready")                 # start schedules waiting for it
    spark = hds.spark()                      # local Spark (bundled builds)
    sdf = hds.spark_table("orders")          # a warehouse table in Spark
    hds.write(sdf, "orders_by_day")          # Spark DataFrames too

Calls work in the main thread of a running cell only.
"""

import json as _json

__all__ = ["table", "sql", "write", "spark", "spark_table", "spark_sql", "stop_spark", "params", "output", "connection", "secret", "emit", "HdsError"]

_MARKER = "\x1e[hds] "


class HdsError(RuntimeError):
    """The app refused or could not carry out a request."""


def _call(op, **args):
    import builtins

    args["op"] = op
    try:
        answer = builtins.input(_MARKER + _json.dumps(args))
    except EOFError:
        raise HdsError("hds calls only work in a cell run from handu Data Studio") from None
    try:
        reply = _json.loads(answer)
    except ValueError:
        raise HdsError("hds calls only work in a cell run from handu Data Studio") from None
    if "error" in reply:
        raise HdsError(reply["error"])
    return reply.get("ok")


def _frame(path, as_pandas):
    import pyarrow.parquet as pq

    t = pq.read_table(path)
    if as_pandas:
        try:
            return t.to_pandas()
        except ImportError:
            pass
    return t


def table(name, warehouse=None, limit=None, as_pandas=True):
    """Read a warehouse table ("table" or "schema.table").

    Returns a pandas DataFrame, or a pyarrow Table if pandas is not installed
    or as_pandas is False.
    """
    path = _call("table", name=str(name), warehouse=warehouse, limit=limit)
    return _frame(path, as_pandas)


def sql(query, warehouse=None, as_pandas=True):
    """Run a read-only query in a warehouse and return its result."""
    path = _call("sql", sql=str(query), warehouse=warehouse)
    return _frame(path, as_pandas)


def write(data, name, warehouse=None, mode="replace"):
    """Write a DataFrame or pyarrow Table to a warehouse table.

    mode is "replace" (the default) or "append". Returns the rows written.
    """
    import pyarrow as pa
    import pyarrow.parquet as pq

    if mode not in ("replace", "append"):
        raise ValueError('mode must be "replace" or "append"')
    if _is_spark_frame(data):
        path = _call("stage")
        _spark_to_parquet(data, path)
        return _call("write", path=path, table=str(name), warehouse=warehouse, mode=mode)
    if not isinstance(data, pa.Table):
        data = pa.Table.from_pandas(data, preserve_index=False)
    path = _call("stage")
    pq.write_table(data, path)
    return _call("write", path=path, table=str(name), warehouse=warehouse, mode=mode)


def params():
    """The notebook's parameters (set in the notebook, or by a pipeline run)."""
    return _call("params") or {}


def output(**values):
    """Record named JSON values as this run's outputs."""
    _call("output", values=values)


def connection(name):
    """Planned: database connections from notebooks are not built yet."""
    raise HdsError("hds.connection is not available yet; use hds.sql with a warehouse")


def secret(name):
    """Planned: secrets in notebooks are not built yet."""
    raise HdsError("hds.secret is not available yet")


def emit(event):
    """Raise the custom event `event` (letters, digits, "_", "-" and ".").

    Schedules waiting for it start their pipelines, in the app or the
    background runtime. A pipeline is never started by an event its own
    run raised. Returns the event's id.
    """
    return _call("emit", event=str(event))


# --- Spark (ADR-0053) -------------------------------------------------------

_SPARK = None

# Settings the app fixes on every session: local mode only, no web UI, every
# address on this computer, no downloads of packages or jars, scratch files in
# the app's own folder.
_SPARK_FIXED = {
    "spark.ui.enabled": "false",
    "spark.ui.showConsoleProgress": "false",
    "spark.driver.host": "127.0.0.1",
    "spark.driver.bindAddress": "127.0.0.1",
    "spark.jars.packages": "",
    "spark.jars.repositories": "",
    "spark.sql.warehouse.dir": None,  # set below
    "spark.jars.ivy": None,
    "spark.sql.session.timeZone": "UTC",
    "spark.sql.execution.arrow.pyspark.enabled": "true",
    "spark.eventLog.enabled": "false",
}

# Environment that would point Spark elsewhere or add options to its JVM.
_SPARK_ENV_DROPPED = (
    "SPARK_CONF_DIR", "SPARK_DIST_CLASSPATH", "PYSPARK_SUBMIT_ARGS", "PYSPARK_DRIVER_PYTHON",
    "PYSPARK_DRIVER_PYTHON_OPTS", "SPARK_SUBMIT_OPTS", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS", "HADOOP_CONF_DIR", "YARN_CONF_DIR", "SPARK_REMOTE",
)


def _spark_runtime():
    import os

    reason = os.environ.get("HDS_SPARK_REFUSED")
    if reason:
        raise HdsError(reason)
    home = os.environ.get("HDS_SPARK_HOME")
    java = os.environ.get("HDS_JAVA_HOME")
    scratch = os.environ.get("HDS_SPARK_SCRATCH")
    if not (home and java and scratch):
        raise HdsError("Spark is not available: this build of handu Data Studio does not include it")
    return home, java, scratch


def spark(cores=None, memory=None):
    """The notebook's local Spark session, started on first use.

    cores: worker threads (default: all processors). memory: the driver's
    memory, such as "2g" (default: Spark's). Spark runs inside this computer
    only: no cluster, no web UI, and no downloads of packages or jars.
    """
    global _SPARK
    if _SPARK is not None:
        return _SPARK
    import glob
    import os
    import sys

    home, java, scratch = _spark_runtime()
    for name in _SPARK_ENV_DROPPED:
        os.environ.pop(name, None)
    os.environ["SPARK_HOME"] = home
    os.environ["JAVA_HOME"] = java
    os.environ["SPARK_LOCAL_IP"] = "127.0.0.1"
    os.environ["SPARK_LOCAL_HOSTNAME"] = "localhost"
    os.environ["PYSPARK_PYTHON"] = sys.executable
    os.environ["SPARK_CONF_DIR"] = os.path.join(scratch, "conf")
    os.makedirs(os.environ["SPARK_CONF_DIR"], exist_ok=True)
    lib = os.path.join(home, "python", "lib")
    for path in [os.path.join(home, "python")] + sorted(glob.glob(os.path.join(lib, "py4j-*-src.zip"))):
        if path not in sys.path:
            sys.path.insert(0, path)
    from pyspark.sql import SparkSession

    threads = int(cores) if cores else 0
    if cores is not None and threads < 1:
        raise ValueError("cores must be 1 or more")
    builder = SparkSession.builder.master("local[%s]" % (threads or "*")).appName("handu Data Studio")
    fixed = dict(_SPARK_FIXED)
    fixed["spark.sql.warehouse.dir"] = os.path.join(scratch, "spark-warehouse")
    fixed["spark.jars.ivy"] = os.path.join(scratch, "ivy")
    tmp = os.path.join(scratch, "tmp")
    os.makedirs(tmp, exist_ok=True)
    os.environ["SPARK_LOCAL_DIRS"] = tmp
    java_opts = ["-Djava.io.tmpdir=" + tmp]
    limit = _memory_limit_mb()
    if limit:
        # The kernel's memory limit (Notebooks > Python) applies to Spark's
        # Java process too. Java reserves far more address space than it
        # uses, so it is sized to fit: a quarter of the limit for its heap
        # (unless memory asks for less) and small fixed reserves.
        if limit < 2048:
            raise HdsError(
                "Spark needs a memory limit of at least 2048 MiB (Notebooks > Python); it is %d MiB" % limit
            )
        heap = limit // 4
        if memory:
            heap = min(heap, _size_mb(memory))
        memory = "%dm" % heap
        java_opts += [
            "-XX:CompressedClassSpaceSize=128m", "-XX:ReservedCodeCacheSize=64m",
            "-XX:MaxMetaspaceSize=192m", "-XX:+UseSerialGC", "-Xss1m",
        ]
        os.environ["MALLOC_ARENA_MAX"] = "2"
    fixed["spark.driver.extraJavaOptions"] = " ".join(java_opts)
    if memory:
        fixed["spark.driver.memory"] = str(memory)
    for k, v in fixed.items():
        builder = builder.config(k, v)
    _SPARK = builder.getOrCreate()
    _SPARK.sparkContext.setLogLevel("ERROR")
    return _SPARK


def _memory_limit_mb():
    """The address-space limit set on this kernel, in MiB, or None."""
    try:
        import resource
    except ImportError:  # Windows: no limits are set there.
        return None
    soft, _ = resource.getrlimit(resource.RLIMIT_AS)
    return None if soft == resource.RLIM_INFINITY else soft // (1024 * 1024)


def _size_mb(text):
    """A Spark memory size ("512m", "2g") in MiB."""
    t = str(text).strip().lower()
    units = {"k": 1 / 1024, "m": 1, "g": 1024, "t": 1024 * 1024}
    try:
        if t and t[-1] in units:
            return max(1, int(float(t[:-1]) * units[t[-1]]))
        return max(1, int(t) // (1024 * 1024))
    except ValueError:
        raise ValueError("memory must be a size such as 512m or 2g, not %r" % (text,)) from None


def stop_spark():
    """Stop the notebook's Spark session, if one is running."""
    global _SPARK
    if _SPARK is not None:
        _SPARK.stop()
        _SPARK = None


def spark_table(name, warehouse=None, limit=None):
    """A warehouse table as a Spark DataFrame (read through a staged Parquet file)."""
    path = _call("table", name=str(name), warehouse=warehouse, limit=limit)
    return spark().read.parquet(path)


def spark_sql(query, as_pandas=False):
    """Run Spark SQL in the notebook's Spark session.

    Returns a Spark DataFrame, or a pandas DataFrame with as_pandas=True.
    Warehouse tables are not visible to Spark SQL until read with
    spark_table and registered, e.g. hds.spark_table("orders").createOrReplaceTempView("orders").
    """
    df = spark().sql(str(query))
    return df.toPandas() if as_pandas else df


def _is_spark_frame(data):
    return type(data).__module__.startswith("pyspark.sql") and hasattr(data, "write") and hasattr(data, "coalesce")


def _spark_to_parquet(df, path):
    """Write a Spark DataFrame to the single Parquet file the app staged."""
    import glob
    import os
    import shutil
    import tempfile

    _, _, scratch = _spark_runtime()
    out = tempfile.mkdtemp(prefix="write-", dir=os.path.join(scratch, "tmp"))
    try:
        target = os.path.join(out, "data")
        df.coalesce(1).write.mode("overwrite").parquet(target)
        parts = sorted(glob.glob(os.path.join(target, "part-*.parquet")))
        if len(parts) != 1:
            raise HdsError("Spark wrote %d files where one was expected" % len(parts))
        shutil.move(parts[0], path)
    finally:
        shutil.rmtree(out, ignore_errors=True)
