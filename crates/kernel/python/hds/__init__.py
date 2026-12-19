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

Calls work in the main thread of a running cell only.
"""

import json as _json

__all__ = ["table", "sql", "write", "params", "output", "connection", "secret", "emit", "HdsError"]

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


def emit(event, **data):
    """Planned: custom events need the background runtime, not built yet."""
    raise HdsError("hds.emit is not available yet")
