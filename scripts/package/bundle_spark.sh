#!/usr/bin/env bash
# Put a JRE and Apache Spark into a release bundle (ADR-0053, D10).
#   scripts/package/bundle_spark.sh <bundle-dir> [platform]
# platform: linux-x64 (the only one built so far).
#
# Runs at packaging time, never in the app. It downloads the pinned Eclipse
# Temurin JRE 17 and Spark 4 distribution named in spark-runtime.lock and
# refuses either unless its checksum matches. The results are <bundle-dir>/jre
# and <bundle-dir>/spark, where the app looks for them (hds_kernel::spark).
# Examples, sample data, SparkR and the Kubernetes and YARN launchers are left
# out: Spark runs only in local mode in the app. Run it after bundle_python.sh,
# so pyspark is precompiled for the bundled Python.
set -euo pipefail
bundle="$(realpath -m "$1")"
platform="${2:-linux-x64}"
here="$(cd "$(dirname "$0")" && pwd)"
lock="$here/spark-runtime.lock"
[[ -d "$bundle" ]] || { echo "no bundle folder $bundle" >&2; exit 1; }

pin() { # component platform -> url algo checksum
  local line
  line="$(grep -E "^$1[[:space:]]+($2|any)[[:space:]]" "$lock")" \
    || { echo "no pinned $1 for $2" >&2; exit 1; }
  read -r _ _ url algo sum <<<"$line"
  echo "$url $algo $sum"
}
fetch() { # url algo checksum dest
  curl --proto '=https' --tlsv1.2 -fsSL -o "$4" "$1"
  echo "$3  $4" | "${2}sum" -c --quiet - \
    || { echo "$(basename "$1") does not match its pinned ${2^^}" >&2; exit 1; }
}

work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
read -r jre_url jre_algo jre_sum < <(pin jre "$platform")
read -r spark_url spark_algo spark_sum < <(pin spark "$platform")
fetch "$jre_url" "$jre_algo" "$jre_sum" "$work/jre.tar.gz"
fetch "$spark_url" "$spark_algo" "$spark_sum" "$work/spark.tgz"

rm -rf "$bundle/jre" "$bundle/spark"
mkdir "$work/jre" "$work/spark"
tar -xzf "$work/jre.tar.gz" -C "$work/jre" --strip-components=1
tar -xzf "$work/spark.tgz" -C "$work/spark" --strip-components=1
rm -rf "$work/spark/examples" "$work/spark/data" "$work/spark/R" "$work/spark/kubernetes" "$work/spark/yarn"
mv "$work/jre" "$bundle/jre"
mv "$work/spark" "$bundle/spark"

env -u JAVA_TOOL_OPTIONS -u _JAVA_OPTIONS -u JDK_JAVA_OPTIONS "$bundle/jre/bin/java" -version 2>&1 | head -1
[[ -d "$bundle/spark/python/pyspark" ]] || { echo "the Spark distribution has no pyspark" >&2; exit 1; }
ls "$bundle"/spark/python/lib/py4j-*-src.zip >/dev/null \
  || { echo "the Spark distribution has no py4j" >&2; exit 1; }
# pyspark's bytecode is compiled now, for the bundled Python, checked by hash:
# the AppImage is read-only, so nothing can be compiled at run time.
py="$bundle/python/bin/python3"
if [[ -x "$py" ]]; then
  "$py" -I -m compileall -q -j 0 --invalidation-mode unchecked-hash "$bundle/spark/python/pyspark" >/dev/null
fi
cat > "$bundle/spark/THIRD_PARTY_SPARK.txt" <<TXT
JRE and Spark bundled with handu Data Studio

Eclipse Temurin JRE $(basename "$(dirname "$jre_url")" | sed 's/%2B/+/') (GPL-2.0 WITH Classpath-exception-2.0)
from $jre_url; its licence and notices are in ../jre/legal and ../jre/NOTICE.

Apache Spark $(cat "$bundle/spark/RELEASE" 2>/dev/null | head -1 | awk '{print $2}') (Apache-2.0)
from $spark_url; LICENSE, NOTICE and licenses/ in this folder list the
licences of the libraries in jars/.
TXT
echo "bundled $(basename "$spark_url" .tgz) and the Temurin JRE in $bundle"
