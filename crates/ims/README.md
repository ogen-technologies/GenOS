# gen-ims

Transport-independent, bounded SIP/SDP primitives for the OGEN IMS owner.
The default crate performs no I/O and allocates no memory. Secrets and SIP bodies are
not formatted by `Debug`; the fixed stream accumulator is erased on reset/drop.

Implemented wire profile:

- SIP/2.0 datagram and incremental stream framing, compact field names,
  Content-Length ambiguity rejection, 8 KiB headers / 16 KiB bodies / 64 fields.
- Caller-buffer request/response encoding with line-injection checks.
- Digest AKA v1-MD5, v2-MD5 and v2-SHA-256, `auth` and `auth-int`, using the
  actual `gen_telephony::uicc::AkaResult`. RAND/AUTN go to the UICC; Ki never
  leaves it. The strongest challenge satisfying operator policy is selected.
  A generation/sequence ticket, expiry and one outstanding request bind the
  returned APDU. AUTS produces only a resynchronization response, never keys
  or proof. `Authentication-Info` must verify before `MutualProof` exists.
- Security-Client/Server/Verify negotiation, retaining the entire server offer
  list verbatim for protected verification. The implemented access profile is
  ESP transport, AES-128-GCM-16 with unique directional salts (`aes-gcm-us`),
  four distinct SPIs and exact UDP/TCP address/port selectors. One consumed
  UICC-derived key context installs the four SAs; rollback or revocation closes
  all of them. Legacy shared-salt GCM, null encryption, AH and tunnel offers
  cannot be selected.
- Client transaction correlation, UDP retransmissions, deadlines, duplicate
  responses, generation revocation and CANCEL/2xx race signalling. T1=500 ms,
  T2=4 s, T4=5 s; no automatic retry after an ambiguous transport failure.
- `registration::Owner` owns the authenticated REGISTER attempt, binding and
  refresh deadline. It requires exact SIP transaction correlation, the matching
  Contact, unambiguous expiry and an actual `Authorization::verify` result before
  activating the staged access. A failed refresh never extends the old binding.
  REGISTER encoding binds method, URI and body to the Digest authorization.
- `security::AccessSet` stages and activates two SA sets without an authentication
  boolean. Matching mutual proof is consumed; the prior set is receive-only for
  at most 32 seconds. Generation, exchange counter, overlapping SPIs and repeated
  key/salt contexts are checked. Authentication candidates do not admit calls.
- `dialog::Dialog` retains UAC/UAS identities, tags, remote target, at most eight
  routes, and independent sequence spaces. It encodes strict/loose routed requests,
  retains ACK CSeq, rejects stale/duplicate requests and commits target refreshes
  only after the transaction owner accepts them. re-INVITE/UPDATE preserve routes;
  their Contact and ACK sequences follow the actual local/remote invitation.
- `server::Transaction` handles cached-response retransmission decisions, CANCEL
  before/after final response, non-2xx ACK, 2xx ACK notification, accepted/confirmed
  timers and application timeout. The caller retains exact response bytes, so
  retransmission cannot repeat an application action or rebuild a new response.
- One SDP audio media section parse/encode, IPv4/IPv6, direction, payload mappings, codec
  parameters and packet time. Multiple audio sections and obsolete folded SIP
  headers return explicit `Unsupported` rather than being misinterpreted.
- Optional `network` adapter sends transactions over an exclusive admitted UDP
  channel of the common resident network owner, including retransmission and
  backpressure. It does not poll devices or own a second network stack. Actual
  IPv4/IPv6 packet exchanges are tested without treating 401 as authentication.

## Ownership and integration

Keep one `Authenticator` per subscription/security generation. Generations must
not be reused when an owner is replaced. Supply a monotonic clock and a fresh
cryptographically random cnonce (32–128 token bytes); this crate does not replace
the entropy owner with a timer. Correlate the ticket with the physical SIM card,
logical channel and APDU transaction before completing it. The 16-RAND replay
ring catches local duplicates; the UICC's authenticated SQN check is the durable
AKA replay defense. An authorization is single-use; transaction retransmission
resends its exact bytes. A new challenge requires a new UICC operation.

The security agreement and key context share the same ticket. Access SAs may
protect the authenticated REGISTER before the final mutual response arrives;
their existence is **not** registration success. The resident IMS owner must
correlate the `MutualProof`, SIP transaction, operator realm, access selectors,
negotiated policy and bearer before admitting a call. Registration lifetime is
bookkeeping only. All constructors are trusted service APIs, not app syscalls.
The network owner still creates/checks transport checksums, handles IP packets
and owns transmission. ESP selectors do not stand in for routing or bearer
admission. No codec, socket or driver is hidden in a parser or UI callback.

Fixed capacities include 4 KiB challenges, 24 challenge parameters, 8 challenge
alternatives, 256 decoded nonce bytes, a 16-entry RAND ring, 2 KiB authorization
headers and 2 KiB security lists with 8 mechanisms/16 parameters per mechanism.
The tested 64-bit owner sizes are 11,728 bytes for the two-slot `AccessSet`,
18,336 bytes for `registration::Owner` (including that set), 4,152 bytes per
`Dialog`, and 304 bytes per server transaction. These hold identities/routes,
keys and state, not SIP response bodies; wire retransmission buffers remain
caller-owned and separately budgeted. Tests cap these owners at 24/32/6 KiB
and 512 bytes respectively.

Crypto, parsing and transforms allocate no memory. An owner budgets the retained
exchange and four SAs on its service storage; SIP stream and packet scratch are
caller-owned. Secret arrays, hash/MAC states and rejected plaintext are erased
through `zeroize`; secrets have no `Debug` or `Clone`. This does not promise
erasure of all compiler-generated register/stack copies or protect from EL1
compromise.

## Explicit unsupported integration

Digest v2 exports the full RFC 4169 masked session keys (16 bytes for MD5,
32 bytes for SHA-256). The present ESP adapter accepts only v1's 128-bit access
keys. It returns `Unsupported` for v2, rather than silently truncating CK'/IK'
or reusing unmasked keys contrary to RFC 4169. Mapping the operator's v2 access
profile to TS 33.203 CK_IM/IK_IM requires an explicit interoperable contract and
independent peer vectors before that restriction can be removed. Selecting a
v2 challenge cannot silently fall back to v1 because access setup failed.

## Host backend and executable composition

With `network`, `host::HostBackend<Uicc, Pdp, Entropy, NetworkMedia>` implements
`gen_telephony::Backend`. `Pdp` supplies an actually admitted packet device,
configuration and observed SIM identity/epochs; `Uicc` accepts a ticketed AUTHENTICATE
APDU and returns the corresponding raw response. Discovery never invents a card,
and stale card/operation/generation responses cannot install keys. PIN management
and autonomous SIM/P-CSCF/profile discovery remain the injected owner's job.

`Bearer::new` constructs one resident `SharedNetwork` above
`protected::Device<D, Security>`. Initial REGISTER has a short, exact-tuple
bootstrap admission. After a correlated challenge and UICC response, SIP uses
ESP exclusively: four SAs, complete selectors, exact `Security-Verify`, and
`Authentication-Info` verification before registration is published. Plain 200
responses are refused. AUTS sends a resynchronization authorization without access
keys. Refresh uses the old protected channel, fresh UICC material and fresh SPIs;
only verified replacement proof extends the binding. Failed ESP never becomes
clear SIP or RTP. IPv4 fragments/options and IPv6 extension/fragment chains are
explicitly refused. The inner IP MTU reserves 40 bytes for ESP; the wrapper never
silently fragments or falls back to plaintext.

Actual TCP handshakes, segmented SIP challenges and a second ESP-protected TCP
connection are tested against an independently encoded peer. The TCP profile
currently provides registration, not incoming call/SMS service: those capabilities
are explicitly limited to UDP until a protected incoming TCP server owner exists.

The bounded voice dispatcher supports one ordinary bidirectional call and one
retired transaction context for duplicate/late responses. Outbound INVITE waits
for media endpoint preparation; Active waits for SIP 2xx/ACK and an observed
media Start. Inbound INVITE publishes a call identity, reserves media only after
Answer, and waits for a valid ACK before Start. CANCEL/late-200 sends ACK then BYE
without capture; duplicate INVITEs/BYEs do not repeat application effects. Local
hold/resume uses re-INVITE and observed media completion. Peer/codec/direction
changes unsupported by the admitted route are ACKed then terminated, never
silently applied. PRACK/100rel, early media, simultaneous active calls, remote
re-INVITE/UPDATE, RFC4028 session timers, authenticated redirects and `nextnonce`
remain explicit unsupported protocol work.

`host::audio::Adapter` composes the admitted PDP endpoint with
`gen_media::voice::Pipeline`, HAL audio and an injected codec worker. Prepare
reserves a port and codec format without opening audio. Start binds the exact
peer before constructing audio, then waits for the actual Running observation.
RTP and RFC4733 DTMF share SSRC, sequence and timestamps. Hold stops publication;
revocation closes the route first and continues asynchronous Stop with the
independent supervisor clock. Hardware generation changes quarantine the adapter.
Only PCMU/PCMA, mono 8 kHz and 20 ms are currently negotiated; a supplied codec's
actual capabilities are checked. No native codec is imported. RTP/AVP is an
explicit admitted media bearer, **not SRTP or an ESP-failure fallback**. The PDP
provider must enforce its radio/media protection policy. No BSP audio/modem
pipeline, AMR worker, IKEv2/ePDG/EAP-AKA/NAT-T tunnel, or SRTP keying is supplied.
The physical devices therefore do not become VoLTE/VoWiFi capable through this
crate's compilation. Operator interoperability/certification remains unproved.
RTCP packet codecs exist in `gen-media`, but periodic RTCP reports and their
session bandwidth/timer owner are not connected to this voice pipeline yet.

`Profile::with_sms` accepts explicit UICC/carrier SMSC number, service-centre PSI
and asserted IP-SM-GW URI. REGISTER then advertises `+g.3gpp.smsip`. The SMS owner
encodes RP-DATA in SIP MESSAGE and distinguishes SIP receipt (including 202) from
RP-ACK acceptance. RP acknowledgements require the protected server channel,
expected asserted gateway, exact In-Reply-To exchange and relay reference.
Unknown/forged replies cannot mark a message accepted. Lost or ambiguous transport
ends the operation as OutcomeUnknown; no SMS is automatically resubmitted.
Incoming SMS, status reports and binary WAP have distinct opaque receipt APIs;
RP-ACK is sent only after `acknowledge_received` signals durable journal commit.
Duplicates do not republish receipts. Private/WAP revocation erases uncommitted
content and rejects late acknowledgements. SMSC/PSI file discovery, RP-SMMA
memory notifications and MSISDN-less multipart extensions remain unimplemented.

These are trusted service APIs, not UI I/O or application syscalls. Host poll
handles at most one PDP observation, one UICC response, one SIP application
message and the shared resident packet budget. Signalling has four owned 4 KiB
output slots and 8 KiB stream buffers. SMS has one MO exchange, two MT receipts
and eight acknowledgement tombstones; overflow applies backpressure. A voice
context retains exact retransmission bytes and a second retired context for
32 seconds. The tested 64-bit HostBackend with AudioAdapter and fixture handles
occupies about 141 KiB (a 160 KiB fixed service-storage ceiling), **plus** the
separately allocated shared network socket storage, security owner and injected
hardware/codec allocations. It belongs in persistent service storage, not an IRQ
stack or per-frame UI object. New call reservations allocate one `Rc` revocation
gate; packet progression does not allocate. The 160 KiB ceiling is not a claim
that all possible injected device/codec types fit it: their storage must be
budgeted independently. Exact host sizes are printed by `tests/host.rs`.

Tests cross the actual UICC decoder, digest proof, ESP, resident IPv4/IPv6 UDP,
TCP, Backend and audio pipeline. The independent wire peer and scripted codec
are test fixtures, not hardware emulation or codec-quality/conformance evidence.
See [connectivity scheduling](../../docs/connectivity-scheduling.md) for the single
supervisor-context ownership restriction and separate TLS-handshake costs.

## Dependencies and validation

Digest uses RustCrypto `md-5 = 0.11.0`, `hmac = 0.13.0`, `sha2 = 0.11.0` with
their `zeroize` features and no default features. Their resolved graph includes
`digest 0.11.3`, `block-buffer 0.12.1`, `crypto-common 0.2.2`, `hybrid-array
0.4.15`, `ctutils 0.4.8`, `cmov 0.5.4`, `typenum 1.20.1`, `cfg-if 1.0.5` and
`cpufeatures 0.3.1`; several were already used by the workspace. The older
digest/HMAC/SHA-2 graph remains for existing TLS/AES dependencies. No cryptographic
algorithm is reimplemented locally. `base64ct 1.8.3`, `subtle 2.6.1` and
`zeroize 1.9.0` handle encoding, comparisons and erasure. ESP primitives and
their dependency policy are described in [gen-ipsec](../ipsec/README.md).

ARM64 builds require `--cfg sha2_backend="soft"`; a compile-time guard rejects
its absence. Both device builders pass this cfg to dependency compilation.
SIMD crypto is not admitted by enabling this crate. Host tests use independent
Python hashlib/HMAC and OpenSSL-backed AES-GCM fixtures, not values generated
with the implementation under test. They cover every digest/qop combination,
rspauth forgery, wrong ticket/epoch/deadline, AUTS, duplicate challenges, selector
failure erasure, replay and all four directional salt/SPIs.

```
source scripts/env.sh
cargo test -p gen-ims -p gen-media -p gen-ipsec --features gen-ims/network --offline
cargo clippy -p gen-ims -p gen-media -p gen-ipsec --all-targets --features gen-ims/network --offline -- -D warnings
RUSTFLAGS='--cfg sha2_backend="soft"' cargo check -p gen-ims -p gen-media -p gen-ipsec --features gen-ims/network --target aarch64-unknown-none-softfloat --offline
```

References: [RFC 3261](https://www.rfc-editor.org/rfc/rfc3261.html),
[RFC 3310](https://www.rfc-editor.org/rfc/rfc3310.html),
[RFC 4169](https://www.rfc-editor.org/rfc/rfc4169.html),
[RFC 3329](https://www.rfc-editor.org/rfc/rfc3329.html),
[TS 33.203 v19.1.0, annexes H/I](https://www.etsi.org/deliver/etsi_ts/133200_133299/133203/19.01.00_60/ts_133203v190100p.pdf),
[RFC 6026](https://www.rfc-editor.org/rfc/rfc6026.html),
[RFC 8866](https://www.rfc-editor.org/rfc/rfc8866.html),
[3GPP TS 24.011 v18.0.0, §§7.3/8.2](https://www.etsi.org/deliver/etsi_ts/124000_124099/124011/18.00.00_60/ts_124011v180000p.pdf),
[3GPP TS 24.341 v17.1.0, §5.3](https://www.etsi.org/deliver/etsi_ts/124300_124399/124341/17.01.00_60/ts_124341v170100p.pdf).
