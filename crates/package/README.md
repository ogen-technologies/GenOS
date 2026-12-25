# Signed native and Studio packages

GAPP1 and GAPP2 retain their existing bytes and signing transcripts. The frozen
public test fixtures in `tests/fixtures/` were made before this extension. Native
applications continue to default to `ABI_VERSION = 5`; Studio projects explicitly
select `PROJECT_ABI_VERSION = 6` and canonical CBOR6. CBOR6 has the same fields as
CBOR5 and changes its ABI/format tags, without adding an AppManifest field.

GAPP3 uses the following little-endian header and payload:

| Offset | Length | Content |
| --- | --- | --- |
| 0 | 8 | `GAPP\0\x03\0\0` |
| 8 | 4 | Canonical manifest length |
| 12 | 4 | Runner ELF length |
| 16 | 4 | Vector resource table length |
| 20 | 4 | Typed Studio program length |
| 24 | manifest length | CBOR6 manifest |
| next | 1952 | ML-DSA-65 publisher public key |
| next | 3309 | ML-DSA-65 signature |
| next | ELF length | Bounded, W^X, ISA-matching executable |
| next | resource length | Existing GAPP2 vector resource format |
| next | program length | Validated `gen_studio::Program` binary |

The signature keeps `PACKAGE_SIGNING_CONTEXT` and authenticates:

```text
header || canonical-manifest || SHA3-256(ELF)
       || SHA3-256(resources) || SHA3-256(program)
```

GAPP3 requires ABI6 and a nonempty program, at most1MiB; the complete package is
still at most2MiB and the manifest at most4096bytes. ABI2–3 use GAPP1 and ABI4–5
use GAPP2. Neither a different header nor an unsigned program appendix can opt
an older package into the new contract.

`Program::decode` validates the bounded model, graph, bindings and expressions.
Its bundle, name, application version and derived permissions must equal the
manifest; `os.*` project bundles are rejected. The ELF must match the signed ISA.
Package verification proves structure and the signature, independently of
publisher trust, installation consent and effective device admission. The host
owns execution of the typed program; this crate does not run project code.

`sign_with_program` and `sign_with_program_and_resources` preserve the existing
Vault API. Their `_using_signer` variants accept a supervisor-owned
`PackageSigner`, without exposing key handles to Studio or the UI. The builder
constructs the complete validated transcript, checks key/signature lengths and
verifies the actual returned signature before returning package bytes. The owner
still authorizes signing and binds it to the active profile and project revision.

`VerifiedPackage::program()` borrows the signed program bytes. The Store authoring
adapter decodes them outside rendering and binds project id/revision/sourceDigest
to `gen_studio::codec::encode(program.project())`; the source digest is independent
of ISA and differs from the program-blob digest. A family must use the same source
and program metadata on both ISA. Package parsing/compilation allocates only in
the service owner, within the existing program/document bounds, never in a frame
or interrupt. No bitmap, surface or rendering capacity is added.

The consumer Store calls the shared Rust structural validator once per verified
package. Contract6 returns `ogen-package-valid:6\n` and one bounded JSON object
(`schema`, `project`, string `revision`, `sourceDigest`, `programDigest`), or JSON
`null` for legacy packages. The worker independently verifies ML-DSA and every
payload digest; the structural validator alone does not authenticate a publisher.
The existing two-process,2s,2048-byte response limits remain in force. An older
validator refuses startup rather than silently skipping program validation.

Host tests cover frozen legacy bytes/signatures, both ISA, actual returned signer
proofs, resource/program tampering, omitted program digests, manifest drift,
canonical source/revision correlation, capacity and old-client catalogue filtering.
`examples/studio_fixture.rs` creates disposable synthetic ELF fixtures for the
Node/WASM/Rust crossing tests; those ELF pages are never installed or executed.
