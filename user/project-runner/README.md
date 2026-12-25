# Studio host runner marker

This is an actual no_std Rust ELF built independently for AArch64 and x86-64.
It contains the retained version1 `OGEN-HOST-PROJECT` marker and a single
fail-closed entry using the existing SDK EXIT/ENOSYS contract. It has no heap,
mutable globals, input, file access, network, program decoder or embedded signing
key. The linker rejects retained mutable data and keeps code/data non-writable.

The ABI6 host interprets the signed Program through its trusted Rust service
owner, with the installed application's identity, permissions and lifecycle.
That admitted path does not execute this marker ELF. Invoking the ELF on a generic
host reports Unsupported and does not pretend to run the project. The package
still signs/verifies the real ELF bytes and its ISA; the BSP supplies these
precompiled bytes to `Runtime::build_project`.
