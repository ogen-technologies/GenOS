# gen-media

Allocation-free RTP v2 framing, bounded RTCP report parsing/encoding,
telephone-event DTMF and a fixed-capacity jitter buffer. Callers inject a
monotonic clock and generation. Device and codec execution are behind explicit
HAL/worker contracts; there is no UI dependency.

The default jitter buffer holds 16 payloads of at most 2 KiB. Every operation
visits at most the configured slots (2–64); polling returns one frame at most.
Sequence/timestamp wrapping is explicit RTP serial arithmetic. Packet contents
are erased on consumption, reset and drop. Statistics contain counts only.

The jitter buffer is constant-duration audio playout, not a codec, adaptive audio resampler,
SRTP authenticator, anti-replay filter or complete media session. Session owners
must authenticate packets and negotiate SSRC, payload type, packet duration,
codec and security before use. Missing frames ask the decoder for concealment;
they are never represented as received network audio. After a bounded empty
run the buffer returns to idle, without continuous deadline wakeups.

RTCP `Compound` validates packet boundaries and reports, not complete SDES/CNAME
session membership. `encode_receiver_report` writes one RR; the session adds
the SDES packet required for a full compound transmission unless reduced-size
RTCP was negotiated.

References: RFC 3550, RFC 4733. No physical audio path, codec quality, operator
interoperability or real-time deadline is claimed by these unit tests.

## PCM ownership

`gen_hal::audio` is the non-blocking mono s16 device boundary. The BSP owns
registers, DMA, clocks and hardware routes. `gen_media::audio::Owner` owns the
session/generation and control sequence, accepts at most four events per poll,
and gives each control a two-second absolute deadline. Command acceptance
does not publish a completed route or a running device. A stale response cannot
reactivate a stopped session. Time rollback, mismatched completion, ambiguous
submission or device failure quarantines the owner; recovery requires a new
owner after the BSP establishes quiescence.

The supervisor must check authorization before start/route/unmute, and revoke
synchronously on permission loss. Muting blocks software capture immediately,
including while an older unmute awaits acknowledgement. Stop supersedes old
controls; its acknowledgement means the driver has stopped DMA and erased its
private buffers. A best-effort Stop is never evidence of that acknowledgement.

PCM frames contain exactly 20 ms at 8/16/48 kHz (160/320/960 samples). Each
private frame is at most 2 KiB including metadata and is erased on reuse,
rejection and drop. A timestamp cannot move backwards, repeat or be in the
future. There is no implicit resampler, truncation, codec or concealment in
this boundary. The owner without a driver is at most 256 bytes, adds no PCM
queue, and has no deadline when idle. Its tests count **zero allocations** in
256 capture/playback cycles at each supported rate, including route, mute and
revocation. These are work/memory guarantees in the host fixture, not measured
hardware latency or acoustic performance.

`audio::Platform` composes the actual BSP device. QEMU and the current MT6763
preview return `Unavailable`; neither a loopback nor this owner advertises a
working microphone, speaker, Bluetooth route or AMR codec. No native codec has
been linked into the kernel by this change.

## Voice composition

`voice::Pipeline` composes the PCM owner, an admitted codec worker and a
peer-bound RTP transport for one 20 ms session. Preparation waits for the actual
audio start acknowledgement. Only explicit activation can send or play data.
The trusted SIP adapter supplies the negotiated format, peer protection,
generation and initial random RTP counters; advertised codec names do not
instantiate codecs. No AMR implementation or native library is imported here.

Two PCM frames, independent transmission/reception scratch, a four-slot jitter
buffer and one pending decode bound memory below 20 KiB excluding the injected
driver/worker/transport owners in the fixture. Encoded frames are at most 1 200
bytes; each poll consumes at most two incoming packets and one playout frame.
Busy never consumes an operation, private partial outputs are erased, and old
queued voice expires after 60 ms. RTP timestamps follow capture time, including
gaps, rather than compressing time after congestion or hold.

Hold erases pipeline buffers and codec state and discards queued transport
input; local capture is blocked before the hardware mute acknowledgement.
Revocation additionally closes codec/transport publication and supersedes
hardware controls through the priority stop. Samples already handed to hardware
cannot be recalled by a software buffer wipe. Stop is complete only after the
device reports quiescence. Clock rollback revokes all three owners.

Seven pipeline tests cover preparation, both directions with a busy decoder,
congestion, hold/resume, source filtering, shared RTP/DTMF sequencing, clock
rollback and priority teardown.
The 256-frame fixture counts zero allocations in progression and teardown. Its
scripted codec checks buffer ownership and framing, not acoustic quality,
standards conformance of an audio codec or operator interoperability. The codec
worker must be admitted separately and remain outside UI/IRQ/SVC execution.

`gen_ims::host::audio::Adapter` reserves its UDP endpoint without opening audio.
Only the admitted SIP Start opens the factory and starts the PCM owner; its
completion waits for actual readiness. PDP loss, hardware-generation changes
and clock rollback close publication immediately. The adapter keeps observing
the priority Stop using the independent supervisor clock after PDP revocation,
without repeatedly issuing Stop or extending its timeout. Its capabilities
describe admitted hardware/codecs before PDP setup; each operation still
requires a current PDP route and negotiated peer. No audio capability is
inferred from network registration alone.
