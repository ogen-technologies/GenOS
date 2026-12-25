#!/usr/bin/env bash
set -euo pipefail

NDK_VERSION=${GEN_CYPHER_NDK_VERSION:-29.0.14206865}
RUST_TOOLCHAIN=${GEN_CYPHER_RUST_TOOLCHAIN:-1.98.0}
SDK_MANAGER=${SDKMANAGER:-}

rustup toolchain install "$RUST_TOOLCHAIN" \
    --profile minimal \
    --component clippy \
    --component rustfmt

rustup target add --toolchain "$RUST_TOOLCHAIN" \
    aarch64-linux-android \
    armv7-linux-androideabi \
    x86_64-linux-android \
    i686-linux-android

if [[ -z $SDK_MANAGER ]]; then
    if [[ -n ${ANDROID_HOME:-} && -x $ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager ]]; then
        SDK_MANAGER=$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager
    elif [[ -n ${ANDROID_SDK_ROOT:-} && -x $ANDROID_SDK_ROOT/cmdline-tools/latest/bin/sdkmanager ]]; then
        SDK_MANAGER=$ANDROID_SDK_ROOT/cmdline-tools/latest/bin/sdkmanager
    fi
fi

if [[ -z $SDK_MANAGER ]]; then
    echo "Rust targets installed. Set SDKMANAGER to install Android NDK $NDK_VERSION." >&2
    exit 69
fi

"$SDK_MANAGER" "ndk;$NDK_VERSION" "platforms;android-37" "build-tools;36.0.0"
