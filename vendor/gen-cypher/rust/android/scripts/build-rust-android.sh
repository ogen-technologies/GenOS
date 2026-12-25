#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <jniLibs-output-directory>" >&2
    exit 64
fi

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ANDROID_PROJECT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)
RUST_ROOT=$(CDPATH= cd -- "$ANDROID_PROJECT/.." && pwd)
OUTPUT_DIR=$1
NDK_VERSION=${GEN_CYPHER_NDK_VERSION:-29.0.14206865}
ANDROID_API=${GEN_CYPHER_ANDROID_API:-24}
ANDROID_ABIS=${GEN_CYPHER_ANDROID_ABIS:-"arm64-v8a armeabi-v7a x86_64 x86"}
CARGO_BIN=${CARGO:-cargo}

case "$ANDROID_API" in
    ''|*[!0-9]*)
        echo "GEN_CYPHER_ANDROID_API must be an integer" >&2
        exit 64
        ;;
esac
if (( ANDROID_API < 24 || ANDROID_API > 37 )); then
    echo "GEN_CYPHER_ANDROID_API must be in 24..37 for this v3 distribution" >&2
    exit 64
fi

if [[ -n ${ANDROID_NDK_HOME:-} ]]; then
    NDK_ROOT=$ANDROID_NDK_HOME
elif [[ -n ${ANDROID_NDK_ROOT:-} ]]; then
    NDK_ROOT=$ANDROID_NDK_ROOT
elif [[ -n ${ANDROID_HOME:-} ]]; then
    NDK_ROOT="$ANDROID_HOME/ndk/$NDK_VERSION"
elif [[ -n ${ANDROID_SDK_ROOT:-} ]]; then
    NDK_ROOT="$ANDROID_SDK_ROOT/ndk/$NDK_VERSION"
else
    echo "Set ANDROID_HOME, ANDROID_SDK_ROOT, or ANDROID_NDK_HOME" >&2
    exit 69
fi

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) HOST_TAG=linux-x86_64 ;;
    Darwin-x86_64) HOST_TAG=darwin-x86_64 ;;
    Darwin-arm64) HOST_TAG=darwin-x86_64 ;;
    *)
        echo "Unsupported NDK build host: $(uname -s)-$(uname -m)" >&2
        exit 69
        ;;
esac

TOOLCHAIN="$NDK_ROOT/toolchains/llvm/prebuilt/$HOST_TAG"
if [[ ! -d $TOOLCHAIN ]]; then
    echo "Android NDK $NDK_VERSION toolchain not found at $TOOLCHAIN" >&2
    echo "Install it with: sdkmanager 'ndk;$NDK_VERSION'" >&2
    exit 69
fi
if ! command -v "$CARGO_BIN" >/dev/null 2>&1; then
    echo "Cargo not found. Install Rust 1.85+ with rustup." >&2
    exit 69
fi

mkdir -p -- "$OUTPUT_DIR"
SECURE_LINK_FLAGS="-C link-arg=-Wl,-z,relro -C link-arg=-Wl,-z,now -C link-arg=-Wl,-z,noexecstack -C link-arg=-Wl,--no-undefined -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384"

build_abi() {
    local abi=$1
    local rust_target
    local clang_target
    local linker_variable

    case "$abi" in
        arm64-v8a)
            rust_target=aarch64-linux-android
            clang_target=aarch64-linux-android
            linker_variable=CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER
            ;;
        armeabi-v7a)
            rust_target=armv7-linux-androideabi
            clang_target=armv7a-linux-androideabi
            linker_variable=CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER
            ;;
        x86_64)
            rust_target=x86_64-linux-android
            clang_target=x86_64-linux-android
            linker_variable=CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER
            ;;
        x86)
            rust_target=i686-linux-android
            clang_target=i686-linux-android
            linker_variable=CARGO_TARGET_I686_LINUX_ANDROID_LINKER
            ;;
        *)
            echo "Unsupported ABI '$abi'" >&2
            exit 64
            ;;
    esac

    local linker="$TOOLCHAIN/bin/${clang_target}${ANDROID_API}-clang"
    if [[ ! -x $linker ]]; then
        echo "NDK linker not found: $linker" >&2
        exit 69
    fi
    if ! rustup target list --installed | grep -Fqx "$rust_target"; then
        echo "Rust target '$rust_target' is missing" >&2
        echo "Install all targets with: $SCRIPT_DIR/install-toolchains.sh" >&2
        exit 69
    fi

    env \
        "$linker_variable=$linker" \
        RUSTFLAGS="${RUSTFLAGS:-} $SECURE_LINK_FLAGS" \
        "$CARGO_BIN" build \
            --manifest-path "$RUST_ROOT/Cargo.toml" \
            --package gen-cypher-android-v3 \
            --target "$rust_target" \
            --profile android-release \
            --locked

    local destination="$OUTPUT_DIR/$abi"
    mkdir -p -- "$destination"
    install -m 0755 \
        "$RUST_ROOT/target/$rust_target/android-release/libgen_cypher_android_v3.so" \
        "$destination/libgen_cypher_android_v3.so"
}

for abi in $ANDROID_ABIS; do
    build_abi "$abi"
done

GEN_CYPHER_NDK_HOME="$NDK_ROOT" \
GEN_CYPHER_ANDROID_ABIS="$ANDROID_ABIS" \
    "$SCRIPT_DIR/verify-native-libs.sh" "$OUTPUT_DIR"
