#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ANDROID_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)
RUST_ROOT=$(CDPATH= cd -- "$ANDROID_ROOT/.." && pwd)
WORK=${GEN_CYPHER_TEST_CACHE:-"${TMPDIR:-/tmp}/gen-cypher-pq-tests"}
mkdir -p "$WORK/classes"
JAR="$WORK/bcprov-jdk18on-1.85.2.jar"
if [[ ! -f "$JAR" ]]; then
    curl -fsSL https://repo.maven.apache.org/maven2/org/bouncycastle/bcprov-jdk18on/1.85.2/bcprov-jdk18on-1.85.2.jar -o "$JAR"
fi
python3 - "$ANDROID_ROOT/tests/bc-1.85.2.lock.json" "$JAR" <<'PY'
import hashlib, json, pathlib, sys
lock = json.loads(pathlib.Path(sys.argv[1]).read_text())
raw = pathlib.Path(sys.argv[2]).read_bytes()
for algorithm in ('sha256', 'sha3_512'):
    if hashlib.new(algorithm, raw).hexdigest() != lock[algorithm]:
        raise SystemExit('Bouncy Castle checksum mismatch: ' + algorithm)
PY
javac -cp "$JAR" -d "$WORK/classes" "$ANDROID_ROOT/tests/BcInterop.java"
export GEN_CYPHER_BC_CLASSPATH="$WORK/classes:$JAR"
cargo test --manifest-path "$RUST_ROOT/Cargo.toml" --locked --test nist_pq
cargo test --manifest-path "$RUST_ROOT/Cargo.toml" --locked --lib bc1852 -- --ignored
