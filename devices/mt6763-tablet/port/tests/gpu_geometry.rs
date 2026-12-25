use gen_graphics::{GraphicsError as Error, MAX_COMMANDS, resources::Content};
use ogen_t40_port::gpu::bifrost::{
    GPU_ID, GpuRange,
    geometry::{QuadInputs, QuadRequest},
};

fn request(count: usize) -> QuadRequest {
    QuadRequest {
        count,
        content: Content::Public,
        corners_offset: 256,
        instances_offset: 512,
        attributes_offset: 256,
        buffers_offset: 320,
    }
}
fn encode(r: QuadRequest) -> Result<QuadInputs, Error> {
    QuadInputs::new(
        GPU_ID,
        GpuRange::new(0x200000, 1024 * 1024).unwrap(),
        GpuRange::new(0x100000, 4096).unwrap(),
        r,
    )
}

#[test]
fn compact_inputs_match_the_pinned_vertex_fetch_abi_from_one_to_a_full_scene() {
    let mut cases = 0;
    for row in include_str!("../../reference/gpu-quad-inputs.hex").lines() {
        let words: Vec<_> = row
            .split_whitespace()
            .map(|w| u64::from_str_radix(w, 16).unwrap())
            .collect();
        assert_eq!(words.len(), 17);
        let count = words[0] as usize;
        let q = encode(request(count)).unwrap();
        assert_eq!(q.attributes(), &words[1..9]);
        assert_eq!(q.buffers(), &words[9..15]);
        assert_eq!(q.invocation(), words[15]);
        assert_eq!(u64::from(q.instance_size()), words[16]);
        assert_eq!(q.addresses(), [0x100100, 0x100140]);
        // Model the descriptor's division/modulus, without the Rust encoder's
        // branch decisions. Every fetch must select its original compact row.
        let b = q.buffers();
        for vertex in 0..count * 4 {
            let corner = if b[0] & 63 == 3 {
                vertex % (1 << (b[0] >> 56))
            } else {
                vertex
            };
            let instance = if b[2] & 63 == 2 {
                vertex >> (b[2] >> 56)
            } else {
                0
            };
            assert_eq!(corner, vertex % 4);
            assert_eq!(instance, vertex / 4);
            assert!(corner * (b[1] as u32 as usize) + 16 <= (b[1] >> 32) as usize);
            assert!(instance * (b[3] as u32 as usize) + 88 <= (b[3] >> 32) as usize);
        }
        cases += 1;
    }
    assert_eq!(cases, 8);
    assert_eq!(core::mem::size_of::<QuadInputs>(), 144);
}

#[test]
fn wrong_owners_counts_alignment_and_overlaps_are_rejected_before_encoding() {
    for count in [0, MAX_COMMANDS + 1, usize::MAX] {
        assert_eq!(encode(request(count)), Err(Error::Capacity));
    }
    for (corners, instances, attributes, buffers) in [
        (257, 512, 256, 320),
        (256, 513, 256, 320),
        (256, 512, 257, 320),
        (256, 512, 256, 321),
        (256, 256, 256, 320),
        (576, 512, 256, 320),
        (256, 512, 288, 320),
        (256, 512, 320, 320),
        (256, 512, 344, 320),
        (256, 512, 4096, 320),
        (256, 512, 256, 4096),
        (256, 1024 * 1024, 256, 320),
        (usize::MAX, 512, 256, 320),
        (256, usize::MAX, 256, 320),
        (256, 512, usize::MAX, 320),
        (256, 512, 256, usize::MAX),
    ] {
        let r = QuadRequest {
            corners_offset: corners,
            instances_offset: instances,
            attributes_offset: attributes,
            buffers_offset: buffers,
            ..request(2)
        };
        assert!(encode(r).is_err(), "{r:?}");
    }
    let memory = GpuRange::new(0x100000, 4096).unwrap();
    assert_eq!(
        QuadInputs::new(GPU_ID, memory, memory, request(2)),
        Err(Error::Invalid)
    );
    let mut r = request(2);
    r.instances_offset = 1024 * 1024 - 128;
    assert_eq!(encode(r), Err(Error::Capacity));
}

#[test]
fn private_or_foreign_revision_never_gains_vertex_input_authority() {
    for epoch in [0, 1, u64::MAX] {
        let r = QuadRequest {
            content: Content::Private { epoch },
            ..request(2)
        };
        assert_eq!(encode(r), Err(Error::Unsupported));
    }
    for id in [0, GPU_ID ^ 1, 0x08602000, u32::MAX] {
        assert_eq!(
            QuadInputs::new(
                id,
                GpuRange::new(0x200000, 4096).unwrap(),
                GpuRange::new(0x100000, 4096).unwrap(),
                request(2)
            ),
            Err(Error::Unsupported)
        );
    }
}
