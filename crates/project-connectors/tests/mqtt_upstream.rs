//! Published upstream codec cases executed against OGEN's no-std feature set.
//! The included files retain their upstream cfg gates; those std/SSO features
//! are deliberately absent from this consumer and its deployed codec.
#![allow(unexpected_cfgs)]
// Each unchanged upstream fixture deliberately owns its own test helper module.
#![allow(clippy::duplicate_mod)]
#[path = "../../../vendor/mqtt-protocol-core/tests/packet-mqtt_binary.rs"]
mod binary;
#[path = "../../../vendor/mqtt-protocol-core/tests/connection-packet_builder.rs"]
mod builder;
#[path = "../../../vendor/mqtt-protocol-core/tests/common-arc_payload.rs"]
mod payload;
#[path = "../../../vendor/mqtt-protocol-core/tests/packet-mqtt_string.rs"]
mod string;
