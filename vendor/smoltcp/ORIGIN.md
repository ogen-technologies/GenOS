# smoltcp 0.14.0 — OGEN memory-erasure extension

Source: crates.io `smoltcp` **0.14.0**, upstream repository
<https://github.com/smoltcp-rs/smoltcp>, license retained in `LICENSE-0BSD`.
The downloaded `.crate` SHA-256 is
`b6f8b28ad56c6e35524a37dd492af5d1a47e31e1a4d175cd12f89c075f01980f`.
The original normalized and author manifests are retained; the normalized
manifest enables an opt-in `ogen-zeroize` feature with `zeroize = 1.9.0`.

The local patch adds only payload-buffer erasure through safe Rust:

- `RingBuffer<u8>::clear_sensitive` erases the full allocated storage, including
  consumed and uninitialized ranges, then resets indices.
- `PacketBuffer::clear_sensitive` resets metadata and erases its payload ring.
- `tcp::Socket::abort_and_clear_sensitive` aborts, erases RX/TX and clears the
  assembler. It leaves the existing tuple available for the standard RST.
- `udp::Socket::close_and_clear_sensitive` closes and erases RX/TX.

No network format, protocol state machine, cryptographic algorithm or native
code is added. This is a narrow reviewed extension, not a claim of an independent
audit of all smoltcp. `gen-network` owns when these APIs are invoked and tests
borrowed-buffer contents, slot reuse and independent authority revocation.
The root patch makes every user of version 0.14.0 resolve to this same source.
