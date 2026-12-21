"""Time the bundled Spark in local mode through the hds SDK (ADR-0053).

    HDS_JAVA_HOME=<bundle>/jre HDS_SPARK_HOME=<bundle>/spark HDS_SPARK_SCRATCH=<private dir> \
    PYTHONPATH=crates/kernel/python <bundle>/python/bin/python3 scripts/bench/spark_local.py <rows>

Prints wall-clock times, one run each, for: starting the session; writing
<rows> order rows as Parquet; reading them back and aggregating by customer;
a Spark SQL join and aggregate; and writing a result as the single Parquet
file hds.write() stages for the warehouse.
"""

import os
import sys
import tempfile
import time

import hds

rows = int(sys.argv[1]) if len(sys.argv) > 1 else 1_000_000
out = tempfile.mkdtemp(prefix="bench-", dir=os.environ["HDS_SPARK_SCRATCH"])


def timed(label, fn):
    t = time.perf_counter()
    result = fn()
    print(f"{label:<55} {time.perf_counter() - t:8.2f} s", flush=True)
    return result


spark = timed("start the session (hds.spark())", hds.spark)
orders = os.path.join(out, "orders")
timed(
    f"write {rows:,} rows as Parquet",
    lambda: spark.range(rows)
    .selectExpr("id", "id % 10000 AS customer_id", "CAST(id % 997 AS DOUBLE) * 1.5 AS amount", "id % 6 AS city")
    .write.parquet(orders),
)
timed(
    "read and aggregate by customer (top 10)",
    lambda: spark.read.parquet(orders).groupBy("customer_id").sum("amount").orderBy("sum(amount)", ascending=False).limit(10).collect(),
)
spark.read.parquet(orders).createOrReplaceTempView("orders")
spark.range(6).selectExpr("id AS city", "concat('city ', id) AS name").createOrReplaceTempView("cities")
timed(
    "Spark SQL join and aggregate by city",
    lambda: hds.spark_sql("SELECT c.name, count(*) AS n, avg(o.amount) AS a FROM orders o JOIN cities c ON o.city = c.city GROUP BY c.name").collect(),
)
by_customer = spark.read.parquet(orders).groupBy("customer_id").sum("amount")
target = os.path.join(out, "staged.parquet")
timed("write 10,000 aggregated rows as one staged Parquet file", lambda: hds._spark_to_parquet(by_customer, target))
timed("stop the session", hds.stop_spark)
