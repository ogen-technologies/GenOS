#!/bin/sh
# Source this file from the project root when using the optional local toolchain.
# The launcher changes to the project root first. An interactive shell's $0
# can point outside the checkout, including at another Rust workspace.
GEN_OS_ROOT=$(pwd -P)
if [ -d "$GEN_OS_ROOT/.tools/rust/bin" ]; then
    export PATH="$GEN_OS_ROOT/.tools/rust/bin:$PATH"
fi
if [ -x "$GEN_OS_ROOT/.tools/node/bin/node" ]; then
    export PATH="$GEN_OS_ROOT/.tools/node/bin:$PATH"
fi
# A fresh clone uses the same cache as the initial `cargo fetch --locked`.
if [ -z "${CARGO_HOME:-}" ] && [ -d "$GEN_OS_ROOT/.tools/cargo-home" ]; then
    export CARGO_HOME="$GEN_OS_ROOT/.tools/cargo-home"
fi
if [ -d "$GEN_OS_ROOT/.tools/qemu/usr/lib/x86_64-linux-gnu" ]; then
    export LD_LIBRARY_PATH="$GEN_OS_ROOT/.tools/qemu/usr/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
if [ -z "${QEMU:-}" ] && [ -x "$GEN_OS_ROOT/.tools/qemu/usr/bin/qemu-system-aarch64" ]; then
    export QEMU="$GEN_OS_ROOT/.tools/qemu/usr/bin/qemu-system-aarch64"
    export QEMU_DATA="$GEN_OS_ROOT/.tools/qemu/usr/share/qemu"
    export QEMU_MODULE_DIR="$GEN_OS_ROOT/.tools/qemu/usr/lib/x86_64-linux-gnu/qemu"
fi
if [ -z "${QEMU_X86:-}" ] && [ -x "$GEN_OS_ROOT/.tools/qemu/usr/bin/qemu-system-x86_64" ]; then
    export QEMU_X86="$GEN_OS_ROOT/.tools/qemu/usr/bin/qemu-system-x86_64"
fi
if [ -z "${OVMF_DIR:-}" ]; then
    for ogen_ovmf_dir in "$GEN_OS_ROOT/.tools/qemu/usr/share/OVMF" /usr/share/OVMF /usr/share/edk2/ovmf; do
        if [ -f "$ogen_ovmf_dir/OVMF_CODE_4M.secboot.fd" ] && [ -f "$ogen_ovmf_dir/OVMF_VARS_4M.fd" ]; then
            export OVMF_DIR="$ogen_ovmf_dir"
            break
        fi
    done
    unset ogen_ovmf_dir
fi

