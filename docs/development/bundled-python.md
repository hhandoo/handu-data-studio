# The bundled Python (Linux)

`scripts/package/bundle_python.sh <bundle-dir> linux-x64` puts CPython and the notebook packages into `<bundle-dir>/python` (ADR-0051). `scripts/package/linux.sh` runs it unless `HDS_BUNDLE_PYTHON=0`.

## Updating the pins

1. Choose a python-build-standalone release.
2. From its `SHA256SUMS`, copy the line for `cpython-3.12.*-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz` into `scripts/package/python-runtime.lock`, as release, file name and SHA-256.
3. With that runtime unpacked, download the wheels:

   ```bash
   python/bin/python3 -I -m pip download --only-binary :all: --dest wheels ipykernel pandas pyarrow
   ```

4. Write each wheel as `name==version --hash=sha256:<sha256 of the file>` into `scripts/package/python-requirements-linux-x64.txt`, one line per wheel.
5. Check the result. Make a bundle into a scratch folder that contains an empty `handu_data_studio` file, then run:

   ```bash
   HDS_TEST_BUNDLE_DIR=<dir> HDS_TEST_PYTHON=<dir>/python/bin/python3 cargo test -p hds-kernel -- --include-ignored
   ```

   ```bash
   HDS_TEST_PYTHON=<dir>/python/bin/python3 cargo test -p hds-service --test notebook
   ```

## The bundled JRE and Spark

`scripts/package/bundle_spark.sh <bundle-dir> linux-x64` puts Eclipse Temurin JRE 17 into `<bundle-dir>/jre` and Apache Spark into `<bundle-dir>/spark` (ADR-0053). Run it after `bundle_python.sh`, so pyspark is precompiled for the bundled Python. `scripts/package/linux.sh` runs it unless `HDS_BUNDLE_SPARK=0`.

To update the pins in `scripts/package/spark-runtime.lock`:

1. JRE: take the `OpenJDK17U-jre_x64_linux_hotspot_*.tar.gz` asset of a Temurin 17 release and its `.sha256.txt`.
2. Spark: take `spark-<version>-bin-hadoop3.tgz` from `https://archive.apache.org/dist/spark/spark-<version>/` and its `.sha512`. The version's pyspark must support the bundled Python.
3. Check the result:

   ```bash
   HDS_TEST_PYTHON=<dir>/python/bin/python3 HDS_TEST_SPARK_BUNDLE=<dir> cargo test -p hds-kernel --test kernel spark
   ```

   ```bash
   HDS_TEST_PYTHON=<dir>/python/bin/python3 HDS_TEST_SPARK_BUNDLE=<dir> cargo test -p hds-service --test notebook spark
   ```

4. Time it with `scripts/bench/spark_local.py` (its docstring gives the command) and update PERFORMANCE_REPORT.md.
