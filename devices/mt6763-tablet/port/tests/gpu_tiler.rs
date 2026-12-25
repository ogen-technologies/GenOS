use gen_graphics::{GraphicsError as Error, MAX_GPU_BYTES, resources::Content};
use ogen_t40_port::gpu::bifrost::{
    GPU_ID, GpuRange,
    tiler::{CONTEXT_BYTES, HEAP_DESCRIPTOR_BYTES, TILER_FEATURES, Workspace, WorkspaceRequest},
};

fn request() -> WorkspaceRequest {
    WorkspaceRequest {
        width: 800,
        height: 1280,
        content: Content::Public,
        heap_offset: 4096,
        heap_bytes: 4096,
        heap_descriptor_offset: 256,
        context_offset: 320,
    }
}

fn encode(r: WorkspaceRequest) -> Result<Workspace, Error> {
    Workspace::new(
        GPU_ID,
        TILER_FEATURES,
        GpuRange::new(0x2ff000, MAX_GPU_BYTES).unwrap(),
        GpuRange::new(0x100000, 4096).unwrap(),
        r,
    )
}

#[test]
fn initial_workspace_matches_pinned_xml_at_small_and_large_bin_boundaries() {
    let mut cases = 0;
    for row in include_str!("../../reference/gpu-tiler-workspace.hex").lines() {
        let words: Vec<_> = row
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap())
            .collect();
        assert_eq!(words.len(), 31);
        let r = WorkspaceRequest {
            width: words[0] as u32,
            height: words[1] as u32,
            heap_offset: 0,
            heap_bytes: words[2] as usize,
            ..request()
        };
        let w = Workspace::new(
            GPU_ID,
            TILER_FEATURES,
            GpuRange::new(0x300000, r.heap_bytes).unwrap(),
            GpuRange::new(0x100000, 4096).unwrap(),
            r,
        )
        .unwrap();
        assert_eq!(w.heap_words(), &words[3..7]);
        assert_eq!(w.context_words(), &words[7..]);
        assert_eq!(w.addresses(), [0x100100, 0x100140]);
        // Every mutable pointer/weight/state starts empty, not an old GPU
        // result; only the hierarchy/extent and checked heap link are set.
        for (i, value) in w.context_words().iter().enumerate() {
            if i != 1 && i != 3 {
                assert_eq!(*value, 0);
            }
        }
        cases += 1;
    }
    assert_eq!(cases, 8);
    assert_eq!(core::mem::size_of::<Workspace>(), 240);
    assert_eq!(HEAP_DESCRIPTOR_BYTES, 32);
    assert_eq!(CONTEXT_BYTES, 192);
}

#[test]
fn heap_and_mutable_descriptors_never_escape_or_overlap_their_owners() {
    for (heap_offset, heap_bytes, descriptor, context) in [
        (1, 4096, 256, 320),
        (4096, 4095, 256, 320),
        (4096, 4097, 256, 320),
        (4096, 4096, 257, 320),
        (4096, 4096, 256, 321),
        (4096, 4096, 256, 256),
        (4096, 4096, 384, 320),
        (4096, 4096, 448, 320),
        (MAX_GPU_BYTES, 4096, 256, 320),
        (0, MAX_GPU_BYTES + 4096, 256, 320),
        (4096, 4096, 4096, 320),
        (4096, 4096, 256, 3968),
        (usize::MAX - 4095, 4096, 256, 320),
        (4096, usize::MAX, 256, 320),
        (4096, 4096, usize::MAX - 63, 320),
        (4096, 4096, 256, usize::MAX - 63),
    ] {
        let r = WorkspaceRequest {
            heap_offset,
            heap_bytes,
            heap_descriptor_offset: descriptor,
            context_offset: context,
            ..request()
        };
        assert!(encode(r).is_err(), "{r:?}");
    }
    let owner = GpuRange::new(0x100000, 8192).unwrap();
    for state in [owner, GpuRange::new(0x101000, 4096).unwrap()] {
        assert_eq!(
            Workspace::new(GPU_ID, TILER_FEATURES, owner, state, request()),
            Err(Error::Invalid)
        );
    }
    let r = WorkspaceRequest {
        heap_offset: MAX_GPU_BYTES - 4096,
        heap_descriptor_offset: 4032,
        context_offset: 3840,
        ..request()
    };
    let w = encode(r).unwrap();
    assert_eq!(w.heap_words()[3], 0x2ff000 + MAX_GPU_BYTES as u64);
    assert_eq!(w.addresses(), [0x100fc0, 0x100f00]);
}

#[test]
fn private_content_foreign_capabilities_and_empty_extents_are_refused() {
    for r in [
        WorkspaceRequest {
            width: 0,
            ..request()
        },
        WorkspaceRequest {
            height: 0,
            ..request()
        },
        WorkspaceRequest {
            width: 65537,
            ..request()
        },
        WorkspaceRequest {
            height: u32::MAX,
            ..request()
        },
        WorkspaceRequest {
            heap_bytes: 0,
            ..request()
        },
    ] {
        assert_eq!(encode(r), Err(Error::Capacity));
    }
    for epoch in [0, 1, u64::MAX] {
        assert_eq!(
            encode(WorkspaceRequest {
                content: Content::Private { epoch },
                ..request()
            }),
            Err(Error::Unsupported)
        );
    }
    for (id, features) in [
        (0, TILER_FEATURES),
        (GPU_ID ^ 1, TILER_FEATURES),
        (GPU_ID, 0),
        (GPU_ID, 0x709),
        (GPU_ID, 0x808),
    ] {
        assert_eq!(
            Workspace::new(
                id,
                features,
                GpuRange::new(0x300000, 8192).unwrap(),
                GpuRange::new(0x100000, 4096).unwrap(),
                request()
            ),
            Err(Error::Unsupported)
        );
    }
}
