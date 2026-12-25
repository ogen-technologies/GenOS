# Native project data

Persistent memories use the same Value wire codec as project documents.
`codec::values` frames an OGSV/1 snapshot with the exact project identity, unique
persistent memory IDs in stable identifier order and validated value types.
Missing memories added in a compatible definition retain their defaults.
Unknown/transient IDs, duplicates, foreign projects, trailing data, excess depth
and nonrepresentable values are refused. Credentials are not part of a snapshot.

The interpreter admits at most 4 MiB of retained state, including Program,
compiled controller data, current values and reserved public projection/plan/job
bounds. Immutable costs are prepared once; replacements adjust the changed
value's counters before mutation. The persistent encoded snapshot is separately
limited to 1 MiB. `restore` validates a whole startup set before replacing any
memory; `persist_values` returns a complete owned snapshot for Background.
Rendering and gestures never perform storage I/O.

`Runtime::read_project_values` and `write_project_values` bind installed ABI6
identity, publisher, manifest bundle/version/schema and the immutable Project
supplied by the trusted verified Program owner. Profile/account scope derives
the root ID. Snapshot metadata and up to 64 chunks are authenticated with the
existing application key, object ID and transaction revision. The manifest
checks project identity/schema, source version, exact length and full digest;
chunks from another revision cannot be mixed into a valid snapshot. A bounded
WritePlan admits all metadata/chunks before writing, and replacement commits
atomically. Unchanged snapshots avoid another commit. Storage/authentication
failure withdraws private runtime authority; there is no plaintext fallback.

Removing an installed native project keeps its encrypted data and wrapped
application key by default. A profile-encrypted retained index (32 entries)
records publisher, bundle, version, artifact, schema and wrapped-key revision.
Reinstallation reloads the same real key, verifies that descriptor and commits
package/registry/key/index together. The same version is accepted only for the
identical artifact; a different same-version artifact, downgrade or schema change
is refused. Rewriting the same wrapped key advances installation incarnation for
notification revocation, without changing its cryptographic material. Prior
permission grants are not restored by reinstallation.

`uninstall_project(..., erase_data=true)` and
`erase_retained_project_data(app)` are explicit destructive choices. They remove
snapshot roots/chunks in every known account and local profile, legacy private
slots and the wrapped key in the same registry/index transaction. Ordinary
updates, failed writes, malformed metadata and remounts never generate a
replacement key to conceal missing retained data. Historical ABI applications
retain their previous uninstall behavior. Authoring-source deletion is separate
from removing an installed application.

The existing object-directory/volume capacities remain unchanged. They may
admit fewer than 32 maximum-size datasets; capacity is checked before a write
rather than enlarged or silently converted. There is no data-schema migration
or external whole-volume rollback anchor in this version.

Tests use disposable encrypted volumes. They cover multi-record snapshots,
account isolation, remount, source/type rejection, replacement and chunk commit
failure, exact reinstallation after an interrupted transaction, retained-key
reuse, explicit erasure, corrupted retention metadata and stale installation
consent. Pure tests also exercise all Value wire kinds, truncation, foreign
identity and aggregate Session/snapshot limits before mutation.
