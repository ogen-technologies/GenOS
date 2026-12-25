# MQTT codec provenance and OGEN erasure patch

Source: mqtt-protocol-core 0.7.9, published crates.io archive, MIT licence
retained in LICENSE. The archive SHA-256 is
`dfc15d368afc375a611d34fcb1e668507efecd7ee3dcf48c73e7e9d8472f6934`.

The local patch does not change packet validation, protocol state, timers,
QoS acknowledgements or reconnect policy. It adds zeroize 1.9.0 and volatile
erasure to the owners of strings, binary authentication fields, shared PUBLISH
payloads and partial receive packets. The last payload owner erases the complete
shared allocation using Arc::get_mut; earlier clones preserve live messages.
Owned String/Vec conversions erase their source after copying into shared
storage. PacketBuilder reset/Drop erases partially parsed frames, including
error and cancellation paths.

Changed upstream files:
- `Cargo.toml`
- `src/mqtt/common/arc_payload.rs`
- `src/mqtt/connection/packet_builder.rs`
- `src/mqtt/packet/mqtt_binary.rs`
- `src/mqtt/packet/mqtt_string.rs`

Added tests: tests/ogen-zeroize.rs. They call the same Zeroize implementation
used by Drop without inspecting freed memory. These tests do not claim that a
raw external Arc kept alive outside the codec is owned or erased by OGEN.
Upstream public raw Arc constructor users retain responsibility for that owner;
OGEN feeds borrowed slices and the patched PacketData owner, never external
unmanaged raw Arc allocations. Debug/Serialize of upstream packets can expose
content and must never be used in service diagnostics.
