# gen-ipsec

ESP AES-128-GCM-16 packet transform using RustCrypto `aes-gcm`, RFC 4106 with
RFC 4303 padding and a fixed 128-packet replay window. The association uses a
32-bit sequence number (ESN is not negotiated here), expires by monotonic time,
packet/byte budgets, and cannot reset its outbound sequence in place. Nonces
combine the negotiated 32-bit salt and a monotonically increasing 64-bit IV.

The owner must install a **fresh directional key/salt** after restart or rekey,
bind the SPI to its authenticated generation, and verify traffic selectors
before forwarding the authenticated payload. These constructors are trusted
service APIs, never application syscalls. The crate provides no IKE, AKA,
IMS-specific KDF, SA negotiation, routing, fragmentation or NAT-T socket owner.

Packets are at most 2 KiB. The caller supplies output/scratch; transforms never
allocate. Failed decryption/padding erases the scratch; rejection never advances
the replay window. Secret structs have no Debug/Clone. Primitive erasure
features are enabled down to AES/GHASH/POLYVAL; hardware/SIMD backends require
separate platform admission and cannot be enabled merely as a performance flag.
As elsewhere in OGEN, this does not promise erasure of all register/stack copies
or defend against a compromised EL1/host.

The standard packet transform and its tests are not a claim that IMS ESP
negotiation or a production VoWiFi tunnel is complete.
