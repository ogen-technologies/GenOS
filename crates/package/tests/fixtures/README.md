# Frozen legacy package inputs

These two public signed fixtures were created with the existing ABI5
`gen-app-tool` binary before the GAPP3 implementation on 2026-11-17. Their ELF
contains only the bounded synthetic pages from `tests/support/mod.rs`, not a
usable application. The temporary sealing/wrapping files were deleted; no
private signing material is included.

`legacy-v1.gapp` uses ABI2/CBOR1/GAPP1; `legacy-v2.gapp` uses ABI4/CBOR4/GAPP2.
The `program` integration test pins their complete SHA3-256 digests and verifies
their original signatures/transcripts and canonical manifest bytes unchanged.
They are never installed or executed.
