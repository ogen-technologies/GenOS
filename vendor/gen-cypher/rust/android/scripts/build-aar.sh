#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ANDROID_PROJECT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

# Prefer the caller's configuration and the standard rustup installation.
if [[ -d ${CARGO_HOME:-$HOME/.cargo}/bin ]]; then
    export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
fi

# Reuse the isolated toolchain prepared for this checkout when Rust is absent.
if ! command -v "${CARGO:-cargo}" >/dev/null 2>&1 \
    && [[ -z ${CARGO_HOME:-} && -z ${RUSTUP_HOME:-} \
        && -x /tmp/gen-cypher-cargo/bin/cargo && -d /tmp/gen-cypher-rustup/toolchains ]]; then
    export CARGO_HOME=/tmp/gen-cypher-cargo
    export RUSTUP_HOME=/tmp/gen-cypher-rustup
    export PATH="$CARGO_HOME/bin:$PATH"
fi
if [[ -z ${GRADLE_USER_HOME:-} && -d /tmp/gen-cypher-gradle ]]; then
    export GRADLE_USER_HOME=/tmp/gen-cypher-gradle
fi

if [[ -z ${ANDROID_HOME:-} ]]; then
    if [[ -n ${ANDROID_SDK_ROOT:-} ]]; then
        export ANDROID_HOME="$ANDROID_SDK_ROOT"
    elif [[ -d $HOME/Android/Sdk ]]; then
        export ANDROID_HOME="$HOME/Android/Sdk"
    elif [[ -d $HOME/Library/Android/sdk ]]; then
        export ANDROID_HOME="$HOME/Library/Android/sdk"
    fi
fi

if ! command -v "${CARGO:-cargo}" >/dev/null 2>&1 || ! command -v rustup >/dev/null 2>&1; then
    echo "Rust is missing: install rustup, then run rust/android/scripts/install-toolchains.sh." >&2
    exit 69
fi

"$ANDROID_PROJECT/gradlew" --no-daemon -p "$ANDROID_PROJECT" \
    --dependency-verification=strict :library:assembleRelease "$@"

printf '\nAAR: %s\n' "$ANDROID_PROJECT/library/build/outputs/aar/library-release.aar"
