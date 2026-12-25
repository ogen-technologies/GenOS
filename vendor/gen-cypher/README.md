<div align="center">

# Gen Cypher · XGEN v7

**Authenticated encryption for messages and files, with independent key lanes.**

**7.0.0** · **Suite `0x0309`** · **JavaScript / TypeScript · Rust · WebAssembly**

[Quick start](#get-started) · [Browser / worker](#wasm) · [Files](#files) · [Cryptography](#cryptography) · [Migration](#migration) · [Français](README_FR.md)

</div>

XGEN encrypts data using a master key and, optionally, an ordered set of additional
secret keys. It combines per-key derivations, dynamic substitution boxes, a derived
transformation schedule, dispersed IV/salt and authentication before plaintext release.
JavaScript, native Rust and browser WASM implement the same current symmetric suite.

> **v7 is the package generation.** The current release is `7.0.0`; its symmetric
> suite is `0x0309` (`777`). Protocol and ABI identifiers remain `3`, so names such as
> `XGF3`, `GenCypherV3Session` and `VERSION = 3` are intentional. An older V3 cipher
> is not necessarily compatible. See [migration](#migration) before upgrading stored data.

## v7 at a glance

| Area | Current behavior |
|---|---|
| Schedule | **6–9 rounds** per message; **7–13 steps** per lane/round, nine families covered over two rounds |
| New diffusion | Whole-block Feistel/KMAC, **8 fixed micro-rounds**, no local variant |
| Ordering | No equal consecutive families, including lane, round and block boundaries |
| Rotation | Derived per-byte rotations followed by a full 16×16 Cauchy MDS layer |
| Shuffle and diagonals | Fixed memory traversal in the block kernels; diagonal distance derived per step/block |
| IV and embedded salt | Each masked, divided into **8–16 fragments**, reordered and inserted at distinct gaps |
| Browser integration | Compiled Rust engine, ESM loader and types under **`/wasm`** |

Version 7 replaces two-pass feedback with eight-round Feistel/KMAC diffusion, removing the mechanism
behind the documented local bias in suite 0x0308. A new suite identifies the changed ciphertexts.
This release includes algorithmic changes,
not just renamed version fields. The [version contract](VERSIONING.md) specifies the
suite, transcripts and compatibility rules.

<a id="get-started"></a>

## Encrypt your first message

```bash
npm install @ogen-technologies/gen-cypher@latest
```

Use a runtime providing Web Crypto (`crypto.getRandomValues`), `TextEncoder` and
`TextDecoder`, such as a recent Node.js runtime or a browser in a secure context.
This self-contained example uses UTF-8 for plaintext and Base64 for the envelope.

```js
import GenCypherSymetric from "@ogen-technologies/gen-cypher/symetric";

const master = crypto.getRandomValues(new Uint8Array(32));
const aad = new TextEncoder().encode("document=42|purpose=content");
let cipher;

try {
  cipher = await GenCypherSymetric.createCypher(master, [], "utf-8", "base64");
  const encrypted = await cipher.encode("Hello, XGEN!", aad);
  const restored = await cipher.decode(encrypted, aad);
  console.log(restored); // Hello, XGEN!
} finally {
  cipher?.destroy();
  master.fill(0);
}
```

**Keep the keys if you need to decrypt later.** The example erases its temporary
key; a newly generated key cannot recover previously stored ciphertext. Use the same
subkeys, order, options and AAD when decrypting. AAD binds public context to a message;
it is authenticated, supplied separately and does not become secret.

### Choose an entry point

| Need | Entry / API | Execution |
|---|---|---|
| Text or bytes in JavaScript | `/symetric` → `GenCypherSymetric` | Async API; CPU work remains in the calling JS context |
| Browser / PWA using Rust | `/wasm` → `GenCypherWasm` | Async initialization, synchronous crypto; use a module worker |
| Files with an authenticated manifest | `/file` → `GenCypherFile` | `Blob` / `File` input, memory or writable output |
| Existing Node stream integration | `/stream` → `GenCypherStream` | Separate legacy record container |
| Native Rust / CLI | `GenCypher`, `FileCipher` | [Rust guide](rust/README.md) |
| Android / React Native | `GenCypherV3Session`, JNI | [Android guide](rust/android/README.md) · [React Native](rust/android/INTEGRATION_REACT_NATIVE.md) |

Use the dedicated `/symetric`, `/file` or `/wasm` entry in a browser; the aggregate
package root also exports the Node stream implementation. The spelling **`symetric`**
is part of the public API. ESM and CommonJS types are included; `/wasm` is ESM-only.

<details>
<summary><strong>CommonJS in Node.js</strong></summary>

```js
const {
  GenCypherSymetric,
  GenCypherFile,
  GenCypherStream,
} = require("@ogen-technologies/gen-cypher");

// /symetric also exports the class directly in CommonJS.
const Symmetric = require("@ogen-technologies/gen-cypher/symetric");
```

</details>

### Keys, options and formats

The JavaScript factory uses positional arguments:
`createCypher(masterKey, subKeys, formatInput?, formatOutput?, salt?, pepper?, aadStatic?)`.

| Argument | Purpose | Contract |
|---|---|---|
| `masterKey` | Main secret | 32 or 64 random bytes |
| `subKeys` | Additional secret lanes | Array, possibly empty; each key is 32 or 64 bytes; order matters |
| `formatInput` | Plaintext input / decoded output | Omit for bytes, or use `utf-8`, `utf-16le`, `hex`, `base64` |
| `formatOutput` | Encrypted envelope representation | Omit for bytes, or use `hex`, `base64` |
| `salt` | Optional fixed derivation salt | 32 bytes; otherwise a fresh salt is generated and embedded per message |
| `pepper` | Optional additional secret | Identical bytes at both ends; at most 64 KiB |
| `aadStatic` | Context shared by an instance | Identical bytes at both ends; at most 64 KiB |

Message AAD is the optional second argument of `encode()` / `decode()` and is also
limited to 64 KiB. With formats omitted, both methods return `Uint8Array` values.
The IV and public layout nonce are generated automatically for each message.

A raw key is not a password. The factory rejects all-zero keys, direct duplicates,
obvious 32/64-byte aliases and repeated 32-byte halves. These checks cannot establish
that caller-supplied keys have sufficient entropy or are statistically independent.

The instance owns copies of keys and binary options, including Node `Buffer` inputs
and views. Erasing the caller's arrays does not erase the instance's copies.
Call `destroy()` in a `finally` block and manage your application's own copies separately.

<a id="wasm"></a>
<a id="rust--webassembly"></a>

## Rust in a browser worker

Import the compiled engine **inside your existing module worker**. npm consumers
need neither Rust nor `wasm-bindgen`. This example includes one additional key lane.

```js
import {
  initGenCypherWasm,
  GenCypherWasm,
} from "@ogen-technologies/gen-cypher/wasm";

await initGenCypherWasm(); // Once per worker.

const master = crypto.getRandomValues(new Uint8Array(32));
const subkey = crypto.getRandomValues(new Uint8Array(32));
const aad = new TextEncoder().encode("document=42|purpose=content");
let cipher;
let plaintext;

try {
  cipher = GenCypherWasm.createCypher(master, [subkey]);
  const envelope = cipher.encode(new TextEncoder().encode("Hello from Rust"), aad);
  plaintext = cipher.decode(envelope, aad);
  console.log(new TextDecoder().decode(plaintext));
} finally {
  plaintext?.fill(0);
  cipher?.destroy();
  master.fill(0);
  subkey.fill(0);
}
```

Only initialization returns a promise. `encode`, `decode`, `encodeFile` and
`decodeFile` are synchronous. Outputs are owned `Uint8Array` values that your worker
protocol can transfer; they do not expose the WASM linear memory. The package does
not create an application worker, message queue or service worker.

**Asset loading.** The default initializer resolves the binary beside its ESM loader.
If a bundler relocates it, supply the emitted URL instead. For a bundler supporting
`?url`, replace the initialization with:

```js
import { initGenCypherWasm } from "@ogen-technologies/gen-cypher/wasm";
import wasmUrl from "@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm?url";

await initGenCypherWasm({ moduleOrPath: wasmUrl });
```

The initializer also accepts a `Response`, bytes or a compiled `WebAssembly.Module`.
Use HTTPS, Web Crypto and a CSP allowing WebAssembly. PWA caches must update the
loader, glue and binary together. A loaded worker cannot switch to another build;
create a new worker when upgrading. The loader verifies ABI and suite, with no
automatic JavaScript fallback. The exported `manifest.json` records build hashes;
it is not a signature or an automatic browser integrity check.

`GenCypherVaultWasm` additionally exposes ML-KEM-768, ML-DSA-65 and derivations via
opaque, usage-checked Rust handles. Its `openCipher()` opens a session from an
`XgenK512` handle without additional subkeys; use `createCypher()` for raw master
and subkey inputs. Handles are local to a vault and worker and must not be persisted.

[Complete WASM guide: options, errors, files, vault and offline loading →](rust/wasm/README.md)

<a id="files"></a>

## Encrypt files

`GenCypherFile` writes **XGF3**, binding the manifest, record order, chunk size,
final record, symmetric suite and file AAD. Use a binary cipher instance, with
both format arguments omitted.

```js
import GenCypherFile from "@ogen-technologies/gen-cypher/file";
import GenCypherSymetric from "@ogen-technologies/gen-cypher/symetric";

const master = crypto.getRandomValues(new Uint8Array(32));
const input = new File(["Confidential document"], "note.txt");
const aad = new TextEncoder().encode("document=note|format=xgf3");
let cipher;

try {
  cipher = await GenCypherSymetric.createCypher(master, []);
  const encoder = GenCypherFile.createTransformers({ cypher: cipher, type: "encode" });
  const encrypted = await encoder.transformFileToBlob(input, { aad });

  const decoder = GenCypherFile.createTransformers({ cypher: cipher, type: "decode" });
  const restored = await decoder.transformFileToBlob(encrypted, { aad, decodeFormat: "v3" });
  console.log(await restored.text()); // Confidential document
} finally {
  cipher?.destroy();
  master.fill(0);
}
```

| Output | JavaScript method |
|---|---|
| `Uint8Array` | `transformFile()` |
| `Blob` | `transformFileToBlob()` |
| Incremental writes | `transformFileToWritable()` |
| Browser save | `saveTransformedFile()` |

The default plaintext chunk is **2 KiB**. Memory outputs default to a **512 MiB**
cap (`maxMemoryOutputBytes`). Other options include `maxOutputBytes`, `signal` and
`onProgress`. One cipher instance processes one file at a time. Expensive key
configurations may require smaller chunks even below these size limits.

For incremental decryption, commit or expose the complete file only after the promise
resolves: a late error can invalidate an already-written prefix. `legacy-v1` and
`auto` select container decoding behavior, not an older cryptographic suite.
`GenCypherStream` retains the separate legacy container for existing Node consumers.

WASM's `encodeFile()` / `decodeFile()` process XGF3 **in memory**, with no streaming
adapter or intermediate progress. Their hard limits are 16 MiB plaintext and 32 MiB
envelope; per-record computation budgets still apply. Native Rust also provides
`Read` / `Write` file APIs.

<a id="key-exchange"></a>

## Provision a key with ML-KEM

The JavaScript provisioning API wraps a symmetric key for an ML-KEM recipient.
Data encryption remains XGEN. It supports `ML-KEM-768` and `ML-KEM-1024` (default).
The current wrapping revision is **5**, bound to the current XGEN suite.

<details>
<summary><strong>Complete wrap / unwrap example</strong></summary>

```js
import GenCypherSymetric from "@ogen-technologies/gen-cypher/symetric";

const pair = GenCypherSymetric.generatePostQuantumKeyPair("ML-KEM-1024");
const key = crypto.getRandomValues(new Uint8Array(32));
const aad = new TextEncoder().encode("recipient=device-001|purpose=xgen-key");
let restored;

try {
  const wrapped = GenCypherSymetric.wrapSymmetricKeyPostQuantum(
    key, pair.publicKey, { suite: pair.suite, aad, formatOutput: "base64" },
  );
  restored = GenCypherSymetric.unwrapSymmetricKeyPostQuantum(
    wrapped, pair.secretKey, { aad, formatInput: "base64" },
  );
} finally {
  restored?.fill(0);
  key.fill(0);
  pair.secretKey.fill(0);
}
```

</details>

Unwrapping verifies authentication and the recipient public-key commitment against
the private key. `inspectPostQuantumWrappedKey()` reports **unauthenticated** metadata.
Public key generation uses system randomness; deterministic seeds are not accepted
by the public API. Possession of the recipient's public key is enough to create a
wrapped envelope: sender identity requires a separate authenticated protocol.
The browser vault's handle-based ML-KEM API is distinct from this raw-key wrapping API.

<a id="cryptography"></a>

## How the current cipher works

### Derivations and message processing

The master and every subkey contribute separate KMAC256 roots. Subkey roots are
bound to the master and to their lane indices/count. Domains separate masking,
layout, encryption, subkey authentication and chaining. Key material is not simply
concatenated into one encryption key.

1. **Frame the plaintext.** Record its internal length and add random cover padding.
   Generate a fresh 32-byte IV and 32-byte public layout nonce; generate a 32-byte
   salt unless one was explicitly supplied.
2. **Derive two families of keys.** Pre-message lanes derive mask/layout keys
   without knowing the hidden IV/salt. Message lanes bind the actual
   IV/salt and context to encryption, authentication and chaining.
3. **Prepare the schedule.** Derive each lane/round's order, step keys, masks,
   substitution boxes and required permutations.
4. **Transform the blocks.** Apply master and subkey lanes successively, with
   per-block derivations, whitening and previous-ciphertext chaining.
5. **Build the dispersed body.** Mask the IV, fragment/reorder/insert it; repeat
   for an automatically generated salt. An explicitly supplied salt stays external.
6. **Authenticate the envelope.** Produce per-subkey tags, the global tag and the
   pre-extraction gate tag, binding the body, parameters and AAD.

```mermaid
flowchart TD
  K["Master + ordered subkeys"] --> D["KMAC256: pre-message / message lanes"]
  P["Plaintext"] --> F["Length + random padding"]
  F --> C["Chained blocks: 7–13 steps per lane/round"]
  D --> C
  C --> L["Masked IV/salt: fragments, order, insertion"]
  D --> L
  L --> A["Subkey tags + global tag + gate"]
  A --> E["Authenticated envelope"]
```

Decryption first checks the **gate**, before extracting hidden material or preparing
S-boxes and the schedule. It recovers the salt, then the IV, verifies their commitment,
verifies subkey/global tags, and only then inverts the pipeline and removes framing.
No plaintext is returned by symmetric `decode()` before these checks succeed.

### Derived round counts and variable schedules

Each message derives **6–9 rounds**, each lane deriving **7–13 steps per round** from the families below.
The master and each subkey retain their own successive transformation lane.

| Family | Role |
|---|---|
| `rotate` | Per-byte ROL8, then a full 16×16 Cauchy MDS matrix (byte branch number 17) |
| `substitute` | Dynamic affine-equivalent inversion S-box: differential uniformity 4, nonlinearity 112 |
| `xor` | Derived byte masking |
| `permute` | Derived permutation, separate from the block shuffle |
| `addition` | Derived byte addition modulo 256 |
| `diffusion` | Balanced whole-block Feistel with eight KMAC256 micro-rounds and derived keys |
| `shuffle` | Bitonic switching network driven by derived 256-bit priorities |
| `diagonal-up-right` | Derived cyclic upward/right translation on an eight-column grid |
| `diagonal-up-left` | Derived cyclic upward/left translation on the same grid |

No equal families are adjacent, including between lanes, rounds and successive
blocks; reversing the schedule preserves this rule. Each diagonal is immediately
followed within its lane by `rotate`, `substitute` or `diffusion`. Every lane/round
also contains at least one adjacent **`substitute` → `rotate`** pair. This gives a
nonlinear layer immediately followed by the complete MDS mixing layer.
Every round retains substitution, rotation/MDS, XOR, addition and Feistel diffusion.
Two complementary pairs drawn from `permute`, `shuffle` and the two diagonals
alternate per lane: **all nine families occur within any two consecutive rounds**.
At eight steps, one additional movement is selected; at nine or more, all nine
families occur. Up to four distinct extra families are inserted in admissible
positions; each family occurs at most twice, with its own step material.

Public catalogues select a valid base order; bounded insertions preserve all
constraints. Individual draws use unbiased rejection, but complete calendars
are not uniformly distributed. Counts, coverage, order and step material use
separate KMAC domains. The round count is bound into authentication and derived
before IV/salt extraction; callers cannot select it. Each lane/round has a distinct
64-byte root, erased after preparation. Details are in [VERSIONING.md](VERSIONING.md).

The v6 S-box is `B(inv(A(x) XOR a)) XOR b` over GF(256), polynomial `0x11b`.
The two binary maps are invertible by construction; all candidates have local
DU = 4, maximum absolute Walsh coefficient = 32, nonlinearity = 112 and degree = 7.
There is no rejection search. These S-boxes belong to the same affine-equivalence
class as inversion; this does not establish a security bound for XGEN.

The full Cauchy matrix mixes each 16-byte tile with byte branch number **17**.
This is a one-layer property: the isolated matrix satisfies `C² = 0x5a · Id`
in GF(256), so repeating it alone does not guarantee further diffusion.
The `diffusion` step splits the block into two halves and applies eight Feistel exchanges. Each
micro-round feeds an entire half to KMAC and XORs the resulting mask into the other half. Eight keys
are derived from the step key and block stream; size, index and domains are bound into the
transcripts. Decryption reverses the micro-round indices. This removes the two-pass feedback
mechanism behind the documented suite 0x0308 prefix bias. It does not prove whole-cipher security or
make visual distances monotonic.
The formulas, domains and accounting are in [VERSIONING.md](VERSIONING.md#diffusion-feistelkmac-à-huit-micro-tours).

Configured block widths are 128–4,096 bytes, subject to keys and budgets.
A lane executes **42–117 steps per block**. More variability does not establish
more cryptanalytic security: the six-round case also needs evaluation, and execution
time can reveal information about the derived work. XGEN is not constant-time.

Admission first checks the guaranteed minimum, then the actual generated calendar
before processing blocks. Runtime limits remain unchanged; a costly draw can reject
a message accepted with another nonce. There is no retry to obtain a cheaper
calendar and no silent reduction of rounds. Use smaller file chunks near limits.
The controlled JS capacity tests use 32 KiB / one 32-byte key, 8 KiB / three 64-byte
keys and 2 KiB / nine 64-byte keys; these are not universal capacity guarantees.

For an `n`-byte block, diagonals use `H = n / 8` rows and `P = lcm(H, 8)`:

```text
up-right: (r, c) → ((r − d) mod H, (c + d) mod 8)
up-left:  (r, c) → ((r − d) mod H, (c − d) mod 8)
d = 1 + OS2IP_BE(derived 32-byte material) mod (P − 1)
```

The distance is bound to the direction, lane, round, step, block and message
context. It is nonzero but can repeat. Whole-block diagonals and the block shuffle
use fixed memory traversal at source level; this does not certify machine-level
constant time. See the [precise algorithms and budgets](VERSIONING.md).

### IV/salt layout and envelope

For **each masked 32-byte value**, three separate derivations determine fragment
sizes, fragment order and insertion gaps. There are 8–16 fragments, each 1–8 bytes;
sizes sum to 32. Orders reject the complete identity but allow individual fixed
points. Distinct insertion gaps separate fragments by support bytes. IV and salt
have separate domains; their masking and layout serve different purposes.

The raw envelope has the following structure, with no fixed public magic:

```text
N[32] || J[64] || G[64] || T[64] || U[64 × subkeyCount] || B
```

`N` is the public layout nonce, `J` the IV/salt commitment, `G` the gate tag,
`T` the global tag, `U` the subkey tags and `B` the dispersed body. For a padded
frame of `f` bytes and `s` subkeys, the binary envelope occupies
`f + 256 + 64s + (embedded salt ? 32 : 0)` bytes, before hex/Base64 encoding.

### Interpreting security and visualizations

- `shuffle`, `permute` and the diagonals move byte positions without changing
  their values. Applying the same permutation to two states preserves their
  Hamming distance exactly; propagation comes from composition with other layers.
  A diagonal is a rigid toroidal translation, not an arbitrary random permutation.
  Movement can be invisible when values repeat, and distance to the original
  plaintext can increase or decrease after either kind of permutation.
- Numerical distance is not bit distance: `7F → 80` differs by 1 numerically and
  by all 8 bits. An independent uniform output differs from a fixed byte by
  **4 bits on average**. Requiring all bits to differ forces its predictable
  complement. Avalanche experiments compare two inputs differing by one bit,
  holding keys, IV, salt, padding and context fixed, and inspect the pipeline
  before authentication tags and IV/salt insertion. They do not require an
  increase at every intermediate step.
- A rotation moves bits; it need not change every bit or byte value. A view labelled
  **ROL8** shows only the first part of `rotate`, before its full MDS layer.
  With fixed parameters, a single nonzero byte difference propagates across its
  16-byte tile. This local property does not prove the security of the full cipher.
- Local S-box guarantees, schedule constraints and avalanche measurements are design
  checks, not a cryptanalytic proof. Adding steps or key lengths does not establish
  a corresponding increase in security strength. A 64-byte tag does not imply
  512-bit security.
- XGEN is a custom construction. This repository does not establish independent
  security validation or superiority/equivalence to a mature AEAD.
- The complete cipher is **not guaranteed constant-time** in JS, Rust or WASM:
  S-boxes, `permute`, layout and schedule construction still depend on secrets.
- Dispersion does not replace masking or conceal all metadata. Envelope size
  exposes size classes and information about salt mode and key configuration.
- Replay protection, sender identity, key identifiers and version routing belong
  to the surrounding protocol. AAD alone does not provide those services.

### Resource limits and lifetimes

The MDS kernel shares field arithmetic using fixed public coefficient masks;
JS framing uses fewer allocations, and Rust/WASM reuses only KMAC's public
initial prefix. These implementation optimizations preserve the exact v7
ciphertexts, derivations, round counts, authentication and resource limits.

The nominal maximum is 64 subkeys, but schedule admission can reject configurations
well below it. Raw input/envelope sizes have a 16 MiB ceiling; framing and computation
budgets impose lower practical limits. Schedule estimates are capped at 96 MiB;
operations account for up to 1,048,576 KMAC calls, 256 MiB of KMAC input/output
and 268,435,456 traversal units, plus a separate pipeline byte-step budget.
An exceeded limit fails without omitting transforms or reducing rounds.

JavaScript snapshots operation inputs before its first suspension and yields at
checkpoints. Some phases remain synchronous; these budgets do not promise a
maximum duration. Rust/WASM calls remain synchronous. Use a worker for browser
crypto work. `destroy()` closes a JS instance and rejects suspended operations at
their next checkpoint. Explicit wiping cannot guarantee erasure of every copy made
by a JS runtime; strings in particular are not mutable secret buffers.

<a id="migration"></a>

## Versions and migration to v7

| Surface | Current identifier |
|---|---|
| npm package, Rust crates, Android release | **`7.0.0`** |
| Symmetric protocol / suite | `VERSION = 3` / **`SUITE_ID = 0x0309` (`777`)** |
| Browser and JNI ABI | `3` |
| File / manifest | `XGF3` / `XGM3`, version `3`, current suite |
| XGEN derivation domains | `xgen:v3:…`, with the current suite in the transcript |
| ML-KEM wrapping | Revision `5`, V5 wrapping domains |
| Native persistence | `GCSL` version `3`, `GCK3` version `3` |

Old suites `0x0301`–`0x0308`, their files/records, older wrapping envelopes and
V2/XGF2 data are incompatible. Revision-5 wraps bound to a preparatory suite are
also incompatible. Public-key commitments change with the suite even for the
same ML-KEM public key; raw ML-KEM/ML-DSA algorithm encodings keep their own versions.

Before replacing an installation with stored data:

1. Retain the original engine, keys, ordered subkeys, options and AAD.
2. Authenticate/decrypt or unwrap with that engine.
3. Re-encrypt/rewrap with `7.0.0` suite `0x0309`, recompute recipient commitments
   and verify recovery with the new engine.
4. Update the JS/WASM assets and PWA cache together and restart affected workers.

Changing a header byte is not migration. The raw symmetric header is implicit;
there is no automatic suite detection, fallback or application migration tool.
[Detailed compatibility contract →](VERSIONING.md#migration)

<a id="development"></a>

## Build and verify

From a source checkout:

```bash
npm ci
npm run setup:wasm
npm run build:package
```

`setup:wasm` installs the pinned toolchain described in
[`rust/wasm/toolchain.json`](rust/wasm/toolchain.json), including `wasm-bindgen`.
Use it if the build reports `wasm-bindgen ENOENT`; inspect readiness with
`npm run check:wasm:toolchain`. These tools are only needed to build the package.

| Command | Purpose |
|---|---|
| `npm run build` | ESM/CJS, declarations and module-contract checks; cleans `bin/`, including previous WASM output |
| `npm run build:wasm` | Build Rust/WASM and its loader, types and manifest |
| `npm run build:package` | Complete JavaScript + WASM package |
| `npm test` | JS behavior, compatibility, ownership, budgets, layout and transform tests |
| `npm run test-properties` | Pipeline properties and empirical diffusion checks |
| `npm run test-correlation` | Distances between randomized encryptions, measured on the pipeline before envelope assembly |
| `npm run test:security:screen` | Bounded differential/linear, bit-dependence, integral and reduced-round screening; about a few minutes with the default corpus |
| `npm run test:wasm` / `npm run test:wasm:browser` | WASM interoperability / real browser worker checks |
| `npm run test:wasm:types` | Browser API consumer typing |
| `npm run check:package` | Versions, exports and WASM source/artifact hashes |
| `npm run build:aar` | Android build with the SDK/NDK prerequisites from its guide |
| `npm run verify:release` | Release gate: tests, full build, package checks and dependency audit |

Native Rust tests also exercise JS interoperability; build CJS first and use a
suitable Rust toolchain: `cargo test --locked --release --manifest-path rust/Cargo.toml`.
Before publishing, run the release gate and inspect `npm pack --dry-run`.
`prepublishOnly` runs the release gate; `prepack` validates the package. A failed or
unavailable audit blocks that gate. Building or packing does not publish.

The avalanche regressions in `npm test` change one bit while holding message
randomness and AAD fixed: 32 plaintext variants are observed after each of the
derived rounds, and 48 key variants cover the master and both subkey lanes in two
32/64-byte configurations. Measurements exclude tags and dispersed IV/salt.
Pure permutations must preserve paired Hamming distance; individual steps need
not increase it. These fixed-corpus checks detect regressions, not cryptanalytic
attacks or a proven security level.

`test-correlation` instead varies message randomness with fixed keys, plaintext
and AAD. It retains **every pipeline byte**, including constant positions, and
does not count envelope tags. Its default is 128 encryptions per key-size profile
on an 8 KiB message. For a shorter diagnostic, use
`CORRELATION_SAMPLES=16 CORRELATION_BYTES=1024 npm run test-correlation`.
Pairwise distances reuse samples and are not independent security experiments.

The [0x0309 validation](SECURITY_HARDENING.md#validation-de-la-suite-0x0309) records the current tests, including reduced-round observations.

The [historical 0x0307 analysis](SECURITY_HARDENING.md#analyse-avancée-de-la-suite-0x0307--5-novembre-2026)
records the previous suite's results. It does not validate 0x0309. The screening
tool now observes the actual variable round boundaries. Statistical screening
remains optional and does not measure cryptanalytic security margins.
`test:wasm` checks tampering, truncation, field splicing and neighboring keys
against the current JS and Rust/WASM engines.

With no build running, `npm run clean:rust -- --dry-run` previews Rust/Android cache
cleanup. `clean:rust` preserves source, installed toolchains and protected deliveries;
`clean:files` removes only obsolete intermediate JS files. See the [Rust guide](rust/README.md).

## Documentation and evidence

| Reference | Scope |
|---|---|
| [VERSIONING.md](VERSIONING.md) | Current algorithms, identifiers, limits and migration |
| [WASM guide](rust/wasm/README.md) | Worker/PWA integration and vault API |
| [Rust guide](rust/README.md) · [Android guide](rust/android/README.md) | Native integrations and builds |
| [Symmetric vectors](__test__/fixtures/symmetric-suite-0309.json) | 9 current-suite interoperability cases |
| [Layout vectors](__test__/fixtures/layout-suite-0309.json) · [transform vectors](__test__/fixtures/transforms-suite-0309.json) | Frozen layout plans and component vectors, including S-boxes and Feistel |
| [Component tests](__test__/algebraic-components.test.js) | Exhaustive field, S-box DDT/Walsh/degree and independent diffusion oracles |
| [Schedule tests](__test__/round-schedule.test.js) | Coverage, boundaries, sampling weights and failure cleanup |
| [Diffusion tests](__test__/diffusion-shuffle.test.js) | Paired plaintext/key differences, per-round measurements and shuffle memory-access traces |
| [Advanced security analysis](SECURITY_HARDENING.md) | Local mathematical guarantees, reproducible screening, adversarial JS/WASM results and unresolved security properties |
| [V3 invention dossier](docs/whitepaper/README.md) · [PDF](docs/whitepaper/XGEN-V3-Whitepaper-FR.pdf) | **Historical** design documentation; not the v7 specification |
| [Android validation archive](rust/android/VALIDATION.md) | Historical delivery evidence; not validation of the current AAR |

Tests cover behavior and interoperability; their success is not a cryptographic
certification. Historical vectors and reports retain their original identifiers.
Package metadata declares the **ISC** license.
