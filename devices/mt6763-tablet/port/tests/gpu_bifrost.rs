use gen_graphics::{
    GraphicsError as Error, MAX_GPU_BYTES,
    resources::{Content, Format, SurfaceDescriptor},
};
use ogen_t40_port::gpu::bifrost::{ClearFramebuffer, ClearRequest, GPU_ID, GpuRange};

fn request(width: u32, height: u32, stride: usize) -> ClearRequest {
    ClearRequest {
        surface: SurfaceDescriptor {
            width,
            height,
            stride_bytes: stride,
            format: Format::Rgba8,
            content: Content::Public,
        },
        pixel_offset: 256,
        framebuffer_offset: 256,
        sample_offset: 1024,
        rgba8: 0x7f123456,
    }
}
fn encode(r: ClearRequest) -> Result<ClearFramebuffer, Error> {
    ClearFramebuffer::new(
        GPU_ID,
        GpuRange::new(0x200000, 64 * 1024 * 1024).unwrap(),
        GpuRange::new(0x100000, 4096).unwrap(),
        r,
    )
}

#[test]
fn all_words_match_independent_pinned_v6_xml_for_small_padded_and_modern_surfaces() {
    let mut cases = 0;
    for line in include_str!("../../reference/gpu-clear-layouts.hex").lines() {
        let words: Vec<u64> = line
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap())
            .collect();
        assert_eq!(words.len(), 33);
        let mut r = request(words[0] as u32, words[1] as u32, words[2] as usize);
        r.pixel_offset = words[3] as usize;
        r.rgba8 = words[4] as u32;
        let fb = encode(r).unwrap();
        assert_eq!(fb.words().as_slice(), &words[5..29]);
        assert_eq!(fb.fragment_payload().as_slice(), &words[29..33]);
        cases += 1;
    }
    assert_eq!(cases, 14);
    assert_eq!(core::mem::size_of::<ClearFramebuffer>(), 224);
}

#[test]
fn bgra_memory_keeps_rgba_tile_clear_and_matches_independent_v6_writeback() {
    let mut cases = 0;
    for line in include_str!("../../reference/gpu-clear-bgra-layouts.hex").lines() {
        let w: Vec<u64> = line
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap())
            .collect();
        assert_eq!(w.len(), 33);
        let mut r = request(w[0] as u32, w[1] as u32, w[2] as usize);
        r.surface.format = Format::Bgra8;
        r.pixel_offset = w[3] as usize;
        r.rgba8 = w[4] as u32;
        let fb = encode(r).unwrap();
        assert_eq!(fb.words().as_slice(), &w[5..29]);
        assert_eq!(fb.fragment_payload().as_slice(), &w[29..]);
        assert_eq!(fb.words()[22] as u32, r.rgba8);
        assert_eq!((fb.words()[16] >> 48) & 0xfff, 0x60a);
        cases += 1;
    }
    assert_eq!(cases, 14);
    assert_eq!(Format::Bgra8.bytes(), 4);
}

#[test]
fn independent_tile_walk_covers_each_pixel_once_without_touching_padding_or_guards() {
    for width in [1u32, 15, 16, 17, 31, 32, 33, 65] {
        for height in [1u32, 15, 16, 17, 31, 32, 33, 65] {
            let stride = (width as usize * 4).next_multiple_of(64) + 64;
            let fb = encode(request(width, height, stride)).unwrap();
            let w = fb.words();
            let payload = fb.fragment_payload();
            let mut hits = vec![0u8; stride * height as usize / 4 + 128];
            // Decode emitted fields, without using the encoder's dimensions or
            // its tile-ceiling calculation in the walk.
            let pixels_x = (w[4] as u32 & 0xffff) + 1;
            let pixels_y = ((w[4] as u32 >> 16) & 0xffff) + 1;
            let min_tile_x = payload[0] as u32 & 0xfff;
            let min_tile_y = (payload[0] as u32 >> 16) & 0xfff;
            let max_tile_x = (payload[0] >> 32) as u32 & 0xfff;
            let max_tile_y = (payload[0] >> 48) as u32 & 0xfff;
            let start = ((w[20] - 0x200000) / 4) as usize;
            let row = w[21] as usize / 4;
            for ty in min_tile_y..=max_tile_y {
                for tx in min_tile_x..=max_tile_x {
                    for y in ty * 16..ty * 16 + 16 {
                        for x in tx * 16..tx * 16 + 16 {
                            if x < pixels_x && y < pixels_y {
                                hits[start + y as usize * row + x as usize] += 1;
                            }
                        }
                    }
                }
            }
            for (i, count) in hits.into_iter().enumerate() {
                let inside = i.checked_sub(64).is_some_and(|n| {
                    n / (stride / 4) < height as usize && n % (stride / 4) < width as usize
                });
                assert_eq!(count, u8::from(inside), "{width}x{height}, offset {i}");
            }
            assert_eq!(w[3], 0); // no frame shader
            assert_eq!(w[7], 0); // no tiler
            assert_eq!(payload[2..], [0, 0]); // no tile map
        }
    }
}

#[test]
fn ranges_reject_non_pages_overflow_and_aliases_before_encoding() {
    for (base, bytes) in [
        (0, 4096),
        (1, 4096),
        (4096, 0),
        (4096, 4095),
        (4096, MAX_GPU_BYTES + 4096),
        (!4095u64, 4096),
        (1 << 48, 4096),
        ((1 << 48) - 4096, 8192),
    ] {
        assert!(GpuRange::new(base, bytes).is_err());
    }
    assert!(GpuRange::new((1 << 48) - 4096, 4096).is_ok());
    for start in [0x100000, 0x101000] {
        assert_eq!(
            ClearFramebuffer::new(
                GPU_ID,
                GpuRange::new(start, 4096).unwrap(),
                GpuRange::new(0x100000, 8192).unwrap(),
                request(16, 16, 64),
            ),
            Err(Error::Invalid)
        );
    }
}

#[test]
fn dimensions_storage_and_descriptor_extent_are_checked_including_last_row_padding() {
    for r in [
        request(0, 1, 64),
        request(1, 0, 64),
        request(65537, 1, 262208),
        request(1, 65537, 64),
        request(17, 1, 64),
        request(16, 16, 65),
        request(16, 16, usize::MAX),
        request(65536, 65536, 262144),
    ] {
        assert!(encode(r).is_err(), "{r:?}");
    }
    for (pixel, fb, samples) in [
        (1, 256, 1024),
        (usize::MAX, 256, 1024),
        (256, 1, 1024),
        (256, 256, 1025),
        (256, 3968, 1024),
        (256, 256, 3904),
        (256, 256, 256),
        (256, 256, 384),
        (256, 384, 256),
        (256, usize::MAX, 1024),
    ] {
        let mut r = request(16, 16, 64);
        r.pixel_offset = pixel;
        r.framebuffer_offset = fb;
        r.sample_offset = samples;
        assert!(encode(r).is_err());
    }
    let pixels = GpuRange::new(0x200000, 4096).unwrap();
    let commands = GpuRange::new(0x100000, 4096).unwrap();
    let mut r = request(1, 4, 64);
    r.pixel_offset = 3840;
    assert!(ClearFramebuffer::new(GPU_ID, pixels, commands, r).is_ok());
    // Last visible pixel would fit, but the complete last row must also fit.
    r.surface.stride_bytes = 128;
    assert_eq!(
        ClearFramebuffer::new(GPU_ID, pixels, commands, r),
        Err(Error::Capacity)
    );
}

#[test]
fn no_private_epoch_alternate_format_or_foreign_revision_can_use_this_probe_encoder() {
    for format in [Format::Alpha8, Format::Xrgb8] {
        let mut r = request(16, 16, 64);
        r.surface.format = format;
        assert_eq!(encode(r), Err(Error::Unsupported));
    }
    for epoch in [0, 1, u64::MAX] {
        let mut r = request(16, 16, 64);
        r.surface.content = Content::Private { epoch };
        assert_eq!(encode(r), Err(Error::Unsupported));
    }
    for id in [0, 0x08602000, 0x60000002, GPU_ID ^ 1, u32::MAX] {
        assert_eq!(
            ClearFramebuffer::new(
                id,
                GpuRange::new(0x200000, 4096).unwrap(),
                GpuRange::new(0x100000, 4096).unwrap(),
                request(16, 16, 64),
            ),
            Err(Error::Unsupported)
        );
    }
}
