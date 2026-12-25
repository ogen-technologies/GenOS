# Connectivity owners

`gen-connectivity` is a reusable `no_std` service layer. It owns bounded Wi-Fi,
Bluetooth and USB lifecycles. Device addresses, firmware and endpoint drivers
belong to BSP adapters implementing `gen_hal::connectivity` traits. The UI
consumes the pure HAL projections and sends typed requests through the kernel
service; it does not depend on this crate.

## Execution and authority

Each command has a nonzero identity, a device generation and a monotonic
deadline. Commands are submitted without waiting; only a matching adapter event
changes actual hardware state. A caller may poll at most 32 events per turn.
Generation and command identity do not wrap. Cancellation must synchronously
fence the cancelled operation's future effects, while teardown progresses
asynchronously. A failed cancellation causes full revocation.

Permission, hardware availability, actual enabled state, current operation and
network reachability are separate facts. Association establishes only a Wi-Fi
link, never Internet access. An absent adapter explicitly reports Unavailable.

Wi-Fi stores at most 64 BSS records and 32 profile records; Bluetooth stores at
most 32 peers and four simultaneous links. Profiles hold opaque credential
references, never passwords. The caller resolves a borrowed credential outside
the UI, then the adapter consumes it into its erasable handshake owner.
`associated_by(operation)` identifies the exact successful association and must
be checked before persisting a newly submitted credential.

`reconnect_candidate` and `connect_profile` support deterministic profile choice
and bounded retries. They perform no credential I/O. Six attempts maximum,
exponential backoff and immediate blocking on authentication failures prevent
busy loops and password retry storms. The resident supervisor must opt into
these helpers and their deadlines; merely saving `auto_connect` does not launch
an implicit operation.

## Reusable coordination and durable preferences

`coordination::Coordinator` is the production coordinator used by the kernel and
host tests. Clock, authority revocation probe, credential store and backend are
injected; no UI type enters this service. Passive requests and operation events
live in `gen-app-contract::connectivity` and are reexported through HAL where
needed. HAL's contract-only dependency is explicitly checked by the architecture
tests; app-contract cannot depend back on HAL or a service.

The coordinator reserves eight live operations and twenty-four event slots.
Each admission reserves space for its terminal event; progress coalesces without
consuming those reservations. Accepted means queued by the driver, never connected.
Only the matching owner completion can produce success. Profile joins and bonds
complete after the encrypted credential commit; a failure preserves the observed
radio state while reporting the persistence error. Fresh authority and clock are
checked after yielding storage work. SecretInput is fixed-capacity, non-clonable
and erased on Drop. It is separate from the UI's editable buffer.

Runtime radio preferences use reserved owner 250, at most sixteen bonds and a
4 KiB encrypted representation. Bond identity is a stable adapter-resolved
32-byte value; each key encoding is bounded to 128 bytes and zeroized on Drop.
Import resolves a fresh PeerId and does not establish a link. Account exit calls
`clear_bond_scope` after radio revocation. Voice/SMS defaults persist stable SIM
identities, never modem slots/epochs; ambiguous or absent matches remain unset.
There is no PDP data service yet, so selecting a data SIM is Unsupported.

## Lock, account changes and USB

Normal screen lock may preserve an already admitted Wi-Fi/Bluetooth link.
Cancel interactive work, clear Wi-Fi private profiles and revoke USB data before
publishing the locked UI. `clear_private_profiles` cancels an outstanding join,
erases metadata/retries and prevents reuse of candidates from an earlier profile
scope without disconnecting an established authorized link. On account exit,
revoke Wi-Fi and call Bluetooth `clear_private_peers`; the credential/adapter
owner must also close its account-specific bond-key scope.

HAL snapshots remain Copy values. Their private copies must be explicitly
cleared with `clear_private` before replacement, withdrawal or Drop. These
methods use Zeroize for identifying bytes and pairing digits. They erase that
copy, not every earlier stack/register copy, and do not change hardware state.

Every USB attach starts charge-only at the adapter, independently of polling.
Data modes require current unlocked authority, supported role/capability and the
exact attachment identity. SelectedFiles requires a nonzero selection grant and
unlock epoch; Developer requires a nonzero authenticated host-key digest with the
same attachment and epoch. The adapter explicitly installs this authority before
a mode request can succeed. Neither settings commands nor host packets grant it. Lock/revoke fences endpoints before
returning; reconnecting the same cable does not restore a data grant. Repeated
locked-state synchronization is idempotent.

## Protocol code and integration limits

The wire modules implement validated, bounded Bluetooth advertising/HCI framing,
Wi-Fi information elements/RSN/EAPOL framing, USB NCM NTB16/NDP16 framing and MTP
container/session/selected-object authorization. Parsers borrow validated slices;
malformed lengths, table cycles, frame/metadata aliases and stale transactions
are rejected before consumption.

`ncm::Network<T>` is an actual `NetworkDevice` adapter over an already admitted
`UsbBulkTransport`. Its RX/TX buffers are 4 KiB each, with at most 32 frames per
NTB and 1,514-byte Ethernet frames. It handles aggregate receive, transmit
backpressure and immediate endpoint fencing with buffer erasure.

`mtp::Server<Transport, SelectedFiles>` is a read-only selected-file transfer
engine. It serves GetDeviceInfo, Open/CloseSession, GetStorageIDs/Info,
GetNumObjects/Handles/Info, GetObject and GetPartialObject. One virtual flat
storage exposes only the explicit capabilities supplied by the trusted file
picker. The server never accepts a filesystem path, traverses directories or
calls a write/delete provider. File basenames are validated UTF-8, encoded as
MTP UTF-16 strings; timestamps, source parents and physical volume capacity are
not exposed. File sizes are limited to `u32::MAX - 12` bytes by this container
implementation; no 64-bit vendor file operation is advertised.

Its core state is bounded below 8 KiB on the tested 64-bit ABI, excluding the
transport/provider-owned state. It sends at most 4 KiB per chunk and processes
at most 16 state-machine steps per poll. Provider metadata must be cached;
asynchronous reads return false until the complete requested chunk is ready.
The service supplies a monotonic clock and an operation timeout up to 120 seconds.
Transmit backpressure retains one prepared chunk without rereading it. Every
step and post-read boundary checks the unlocked selection epoch and capabilities.
Changing a selected object revision revokes the connection conservatively.
Cancel, timeout, reset, lock and Drop fence queued transfer bytes and erase
staging buffers. Bytes already transmitted before a revocation cannot be recalled.

The MTP transport contract includes end-of-container short-packet/ZLP semantics;
the HAL Ethernet bulk transport alone cannot supply that guarantee. A BSP binds
the bulk endpoints, cancellation/reset and EP0 requests. `Server::control`
handles Still Image CancelRequest, DeviceReset and GetDeviceStatus with exact
interface, direction, value and payload checks; unsupported requests must stall.
No events, writable objects or optional MTP property extensions are advertised.
This subset has host transport tests, not USB-IF certification or an end-to-end
test against a desktop MTP client.

`descriptors` encodes USB2 charge-only, MTP, NCM and composite configurations,
Full/High Speed strings and explicit dual-speed qualifier descriptors. The board
provides its assigned VID/PID, endpoints, power declaration and identity strings.
Configuration output is at most 124 bytes, string output 254 bytes; the retained
descriptor plan is 80 bytes on the tested 64-bit ABI. The data profile must match
actual class endpoint behavior; charge-only does not claim a negotiated power
contract. NCM descriptors do not implement CDC control negotiation themselves.

These components are not a WPA supplicant, a Bluetooth host stack or USB
controller driver. No wpa_supplicant, Zephyr, Embassy or TinyUSB port is claimed.
Hardware firmware, adapter binding to encrypted bond storage, authenticated developer transport,
controller/class binding and actual radio drivers remain adapter integration
work. Host tests do not prove interoperability or radio performance.

## Validation

Run `cargo test -p gen-connectivity` and
`cargo clippy -p gen-connectivity --all-targets -- -D warnings` after sourcing
`scripts/env.sh`. Tests drive queued transport events, including late completions,
revocation, lock, pairing consent, profile-scope changes, delayed retries,
malformed wire inputs, external-format fixtures and NCM transport backpressure.
No test flashes a device or opens a personal vault.
