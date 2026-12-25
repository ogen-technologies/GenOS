# Project connectors

`gen-project-runtime` remains deterministic and independent of HAL/network I/O.
Its pure `protocol` module owns bounded TCP framing and the rmodbus 0.12.2
request/response binding. `gen-project-connectors` owns background protocol
sessions, the admitted queue and gen-network composition. The UI only receives
projections and emits typed requests.

## Ownership and admission

`admitted::Io<NetworkPort>` holds at most four jobs and unconsumed cancellation
receipts in total. `Scope` binds application, complete AppInstanceId, service
epoch, interpreter session, project identity and exact revision. Tickets are
unique within that scope. `host(scope, project, now_ms)` only queues bounded
owned data; it performs no I/O. The trusted backend revalidates current instance,
project scope and permission at dispatch and throughout a running request.

Mutations wait for `review()` and an exact `approve(scope,ticket)` from trusted
composition; the project cannot grant itself approval. `cancel_scoped` and
`retire_scope` preserve an indeterminate result once an effect may have reached
the transport. Queue admission never means execution, durable notification or
remote business commit. Neither Io nor Driver has a reconnect/retry branch.
After an indeterminate result, a supervisor must reconcile with the peer before
initiating any replacement mutation.

`kernel/src/projects/io.rs` composes the shared service Network and the existing
notification broker. Bindings supply host/port/IP and a trusted CA outside the
project document. IPv4 unicast literals work without a DNS binding only when the
connection explicitly opts into cleartext; credentials are refused on cleartext.
HTTPS requires an admitted CA, matching SNI/host/port and a valid wall clock.
Unknown hostnames report unavailable rather than selecting an implicit public
resolver or borrowing another project's endpoint. Existing policy foreground,
expiry, privacy revision, Internet kill and service epoch remain authoritative.
A Once grant is spent at dispatch, rather than once per packet.

Credentials are resolved by trusted app/scope/slot ownership. HTTP and WebSocket
support Basic/Bearer. MQTT supports username/password on encrypted transport;
Bearer-to-MQTT mappings are unavailable because there is no standard implicit
mapping. ClientCertificate is accepted only from a Port that actually provides
client authentication; the current NetworkPort supplies server-authenticated
TLS, and does not claim mTLS. Raw credentials never enter project documents,
projections, notifications or diagnostics.

## Protocol semantics

| Protocol | Implemented exchange and receipt |
| --- | --- |
| HTTP(S) | GET/POST/PUT/PATCH/DELETE, strict HTTP/1.x header framing, Content-Length, chunked and close-delimited bodies, bounded interim replies. Returns `{status,body}`; a non-2xx status is preserved rather than presented as success or automatically retried. No redirects or ambient cookies. |
| WebSocket | Verified RFC6455 Upgrade/accept hash, unpredictable client masks, fragmented text/binary messages, Ping/Pong and close validation. The shared gen-network guard remains text-only by default for Push; binary requires the connector's explicit option. Returns the next complete message, not an invented business acknowledgement. |
| MQTT 3.1.1/5 | CONNECT/CONNACK, clean session, QoS0/1/2 publish and subscription. QoS0 returns a `transport` receipt; QoS1 waits PUBACK and QoS2 waits PUBCOMP. Broker acknowledgement does not mean an actuator executed a command. A subscription request returns one delivered message; QoS2 reception waits PUBREL and flushes PUBCOMP before completion. No session restoration or offline mutation replay. |
| TCP/TLS | Fixed, delimiter or 1/2/4-byte length-prefix framing, both endian orders. The request and next complete inbound frame share one admitted stream. Protocol-specific business correlation remains explicit in the project. |
| Modbus TCP | FC1/2 (≤2000 bits), FC3/4 (≤125 registers), FC5/6, FC15 (≤1968 coils), FC16 (≤123 registers). Transaction/unit/function/MBAP length, count, write echoes and unused coil bits are verified in front of the mature codec. Exceptions and malformed/cross-transaction frames fail closed. |

HTTP JSON and structured outgoing payloads preserve integer and millionth
precision; a nonrepresentable decimal is refused, never silently rounded through
f64. Unstructured UTF-8 replies are Text. Binary replies are represented as
`{encoding:"base64",data:"..."}`. A network response becomes memory content only
after the interpreter receives a current, successful completion.

Notifications first await broker channel registration, then publication, then a
committed/unchanged receipt. The next sequence is read from authenticated durable
channel state; it never derives from an interpreter counter or reboot timestamp.

## Bounds and cancellation

Messages are limited to 16 KiB, HTTP headers to 4 KiB/48 fields, and WebSocket
messages to 64 fragments. Protocol outbound queues have four packets, each at
most 20 KiB; upstream MQTT receive maximum is one in-flight QoS message and its
packet size is limited before body allocation. Framing reserves 16 KiB+4 once.
The adapter has one 4 KiB incoming and one outgoing mailbox, persistent receive/
send futures and two 18,432-byte TLS record buffers. Application work per poll is
bounded to a 4 KiB read and write plus four complete wire frames; processing a
TLS record can additionally use the existing bounded TLS record scratch.

Deadline/clock rollback, epoch withdrawal and cancellation drop the one stream,
protocol state and private owned buffers. Cancelling a connector neither resets
the network device nor revokes unrelated streams. Pending TLS record futures
survive ordinary polls; they are dropped only when the whole operation becomes
terminal. Mandatory ACKs are flushed before returning a parsed receipt.

The pinned MQTT source and its erasure-only local patch are documented in
`vendor/mqtt-protocol-core/OGEN-PATCH.md`: five upstream files, published archive
hash and licence, no change to MQTT session/validation/QoS logic. Its owned
strings, authentication buffers, packet-builder partial frames and final shared
payload owner use volatile erasure on drop. This adds bounded linear erasure
work outside display cadence. No claim is made about unmanaged raw Arc owners
outside that boundary, or complete elimination of compiler/CPU transient copies.

## Validation

`cargo test -p gen-project-connectors -p gen-network --locked --offline` exercises
fragmentation, backpressure, all HTTP verbs, ambiguous mutation cancellation,
scoped collision/revocation, actual shared network admission, MQTT QoS and
subscription handshakes, Basic credentials and strict WebSocket framing. The
consumer executes 78 unchanged upstream MQTT owner/parser tests against the
same no-std feature set, plus explicit erasure checks. Pure Modbus/framing cases
are in `gen-project-runtime/tests/protocol.rs`. The native notification sequence
case verifies durable remount and source isolation. Reports belong under
`artifacts/studio-connectors/`.

These are protocol/admission and host proofs. They do not certify every broker,
industrial device, DNS deployment, TLS client-certificate BSP or physical NIC.
A configured endpoint and a real current permission remain required at runtime.

## Protected local access credentials

Studio's applied connection configuration emits only a logical slot and an
explicit Basic/Bearer kind. The supervisor verifies the live Studio instance,
service epoch, current profile/account, canonical project revision, exact
connection and TLS configuration before opening an OS-owned prompt. Long
hostnames are shown completely in a destination review before any input. The
assistant is cancelled before the prompt opens; application events and assistant
navigation do not receive its input.

The prompt reuses the system's zeroizing `SecretBuffer`: 253 bytes for a Basic
username, 1,024 bytes for a password or Bearer token. Legacy authentication keeps
its original `Secret` alias and 128-byte capacity. Both credential fields display
only masks; secret bytes are absent from AppScene, Program, public projections,
effects, renderer command arenas and diagnostic output. Save moves the buffers
once through a private service handoff. Close, replacement, lock, revocation and
failed submission erase the input. Replacing or deleting an existing access
requires a distinct, presented confirmation.
Input validation is shared by the editor and storage owner. Invalid input stays
masked and cannot be submitted; no character is silently stripped from a token
or identity.
An overflow displays a field error and blocks saving until that field is
explicitly cleared; an incomplete token is never accepted as a successful edit.

`Runtime::project_credentials` owns the Gen-Cypher scoped encrypted records and
an encrypted index. Studio preview and each installed AppId have separate
namespaces; profile and Cloud account scopes remain separate. The index admits
32 connections per owner/scope, reserves its bounded transaction before writing,
and uses optimistic concurrency for both index and record. Each record binds
ProjectId, ConnectionId, logical slot, authentication kind, protocol, TLS-only
host/port and creation revision. A cosmetic project revision can keep an
unchanged endpoint; a changed destination or type cannot silently reuse access.
The prompt authorization itself always requires its exact current revision,
instance, epoch, data scope and policy revision at consumption.

Saving a source prunes removed or unsupported connection slots in the same
transaction. Deleting a source removes its credentials atomically. Retiring an
installed project preserves its credentials with its data by default; explicit
data erasure removes all credential slots for known profile/account scopes.
Preview access is never automatically copied to an installed project.

Installing an updated signed Program also prunes unreachable connection slots
and former ProjectIds across every known profile/account scope, in the package
and registry transaction. Unchanged connections retain their encrypted access.
The installation owner reuses its verified package for review and extraction;
it does not add another signature verification for this pruning. It reserves
the additional encrypted indexes before writing, checks cancellation, and
retires the prior application instance. Tests fill all 32 slots in two scopes,
replace the ProjectId and prove that both namespaces can be configured again.
A failed directory flush after writing the candidate package and prune records
must retain the prior package and both old credential sets on remount.

The background connector resolves this real encrypted owner immediately before
constructing its transport. Configuring access grants no Internet permission,
CA, DNS result or client certificate. Existing TLS/endpoint admission remains
required: a configured access slot alone cannot make an unavailable HTTPS
binding ready. MQTT accepts Basic only; implicit Bearer mappings and mTLS remain
unavailable until separately implemented and qualified.

Evidence is retained in `artifacts/studio-connectors/credentials-*`: real vault
remount, account/app/project separation, stale consent, endpoint changes,
interrupted replacement, pruning/capacity and installed-data retirement tests;
protected input, replacement/deletion review, lock and late-touch refusal,
masked-pixel equivalence and zero-allocation warm CPU/GPU drawing. Synthetic PNG
previews are public fixtures, not proof of a physical network deployment.

## Device/deployment endpoint table

A deployment can explicitly bind project hostnames to IPv4 endpoints and their
own public TLS trust with `GEN_OS_PROJECT_BINDINGS=/absolute/path/projects.json`:

```json
{
  "schema": 1,
  "bindings": [
    {
      "host": "industrial.example",
      "port": 443,
      "ip": "192.0.2.2",
      "ca": "certificates/industrial-root.der",
      "allow_cleartext": false
    }
  ]
}
```

Set this variable on the existing `scripts/device.py build` invocation for the
chosen BSP. `ca` resolves relative to the JSON file; provide the actual public
DER trust certificate for that deployment. The sample hostname/address above
are documentation placeholders. This table admits only the exact host/port;
the project must still declare its endpoint, receive Internet permission, pass
TLS name/chain/time verification and configure its separate access slot. No
certificate, DNS server or secret is generated. Cloud and Store trust are never
borrowed. Without the variable, the table is empty and an unbound HTTPS project
reports unavailable. This is an explicit static host-to-IP binding, not a new
implicit DNS resolver.

The build validates schema, known fields, ASCII DNS labels, unicast IPv4, unique
case-insensitive host/port, explicit cleartext choice and bounded regular CA
files. It rejects missing TLS trust; `ca:null` is allowed only with an explicit
`allow_cleartext:true`, and the project must independently opt into cleartext.
Credentials remain prohibited on that path. The existing TLS provider validates
the opaque DER certificate; malformed/untrusted material never makes a stream
ready. Invalid deployment input fails the build. An invalid runtime declaration
fails closed to an empty table with a public diagnostic.

The table holds at most 32 entries, each with at most 8,192 public CA bytes and a
253-byte hostname: at most 256 KiB of certificate data in the image and the same
bounded owned CA data in the Background bindings, plus less than 10 KiB of entry
metadata. It adds no screen surface, graphic polling or per-frame allocation.
Release provenance includes normalized endpoint metadata and each certificate's
SHA-256, independent of workstation paths. A CA change therefore changes the
build identity even when the JSON filename remains the same.

`credentials-auth-buffer.log` additionally verifies maximal Basic and Bearer
HTTP POST construction: exact unchanged wire bytes and zero reallocations after
credentials enter the constructor. Basic pairing, Base64 and Authorization
buffers are sized with checked lengths before private insertion; the HTTP
header/body is appended once into a checked final buffer, avoiding an unwiped
credential-bearing allocation during growth. These are allocation/work proofs,
not hardware latency or FPS measurements.
