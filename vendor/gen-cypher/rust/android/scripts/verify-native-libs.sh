#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <jniLibs-directory>" >&2
    exit 64
fi

JNI_LIBS=$1
NDK_ROOT=${GEN_CYPHER_NDK_HOME:-${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}}
ANDROID_ABIS=${GEN_CYPHER_ANDROID_ABIS:-"arm64-v8a armeabi-v7a x86_64 x86"}

if [[ -z $NDK_ROOT ]]; then
    echo "GEN_CYPHER_NDK_HOME or ANDROID_NDK_HOME is required" >&2
    exit 69
fi

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) HOST_TAG=linux-x86_64 ;;
    Darwin-x86_64|Darwin-arm64) HOST_TAG=darwin-x86_64 ;;
    *) echo "Unsupported verification host" >&2; exit 69 ;;
esac

READELF="$NDK_ROOT/toolchains/llvm/prebuilt/$HOST_TAG/bin/llvm-readelf"
if [[ ! -x $READELF ]]; then
    echo "llvm-readelf not found at $READELF" >&2
    exit 69
fi

for abi in $ANDROID_ABIS; do
    library="$JNI_LIBS/$abi/libgen_cypher_android_v3.so"
    if [[ ! -f $library ]]; then
        echo "Missing native library for $abi: $library" >&2
        exit 66
    fi

    program_headers=$($READELF -lW "$library")
    dynamic_section=$($READELF -dW "$library")
    symbols=$($READELF --dyn-syms -W "$library")

    load_count=0
    while read -r alignment; do
        [[ -z $alignment ]] && continue
        ((load_count += 1))
        if (( alignment < 0x4000 )); then
            echo "$abi library has a LOAD segment aligned below 16 KiB" >&2
            exit 65
        fi
    done < <(awk '$1 == "LOAD" { print $NF }' <<<"$program_headers")
    if (( load_count == 0 )); then
        echo "$abi library has no LOAD segment" >&2
        exit 65
    fi
    if ! grep -Fq 'GNU_RELRO' <<<"$program_headers"; then
        echo "$abi library has no GNU_RELRO segment" >&2
        exit 65
    fi
    if ! grep -Eq '\(FLAGS(_1)?\).*NOW' <<<"$dynamic_section"; then
        echo "$abi library is missing BIND_NOW" >&2
        exit 65
    fi
    if grep -Eq 'GNU_STACK.*E[[:space:]]+0x' <<<"$program_headers"; then
        echo "$abi library requests an executable stack" >&2
        exit 65
    fi
    if grep -Fq '(TEXTREL)' <<<"$dynamic_section"; then
        echo "$abi library contains text relocations" >&2
        exit 65
    fi
    for method in \
        nativeApiVersion nativeCreate nativeDestroy nativeCipherWidth \
        nativeEncode nativeDecode nativeEncodeFile nativeDecodeFile \
        nativeCapabilities nativeGenerateMaterial nativeDestroyMaterial nativeImportRecoveryKey \
        nativePublicKey nativeValidateKemPublicKey nativeEncapsulate nativeDecapsulate \
        nativeSign nativeVerify nativeDerive nativeOpenXgen nativeSeal nativeUnseal \
        nativeImportSecret nativeBindSecret nativeDeriveComposed nativeHkdfPair nativeProtocolOutput nativeVerifyMac; do
        if ! grep -Fq "GenCypherV3Native_$method" <<<"$symbols"; then
            echo "$abi library is missing JNI v3 export $method" >&2
            exit 65
        fi
    done
done

echo "Verified Android ELF hardening and JNI v3 exports for: $ANDROID_ABIS"
