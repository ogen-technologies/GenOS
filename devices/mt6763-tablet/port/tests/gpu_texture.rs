use gen_graphics::{
    GraphicsError as Error,
    resources::{Content, Format, SurfaceDescriptor},
};
use ogen_t40_port::gpu::bifrost::{
    Coordinates, Filter, GPU_ID, GpuRange, LinearTexture, TextureRequest,
};

fn request(width: u32, height: u32, stride: usize) -> TextureRequest {
    TextureRequest {
        surface: SurfaceDescriptor {
            width,
            height,
            stride_bytes: stride,
            format: Format::Rgba8,
            content: Content::Public,
        },
        pixel_offset: 256,
        descriptor_offset: 256,
        plane_offset: 320,
        sampler_offset: 352,
        filter: Filter::Linear,
        coordinates: Coordinates::Normalized,
    }
}
fn encode(r: TextureRequest) -> Result<LinearTexture, Error> {
    LinearTexture::new(
        GPU_ID,
        GpuRange::new(0x200000, 64 * 1024 * 1024).unwrap(),
        GpuRange::new(0x100000, 4096).unwrap(),
        r,
    )
}

#[test]
fn textures_at_phone_sizes_match_all_fields_of_the_independent_pinned_xml() {
    let mut cases = 0;
    for line in include_str!("../../reference/gpu-texture-layouts.hex").lines() {
        let words: Vec<u64> = line
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap())
            .collect();
        assert_eq!(words.len(), 15);
        let mut r = request(words[0] as u32, words[1] as u32, words[2] as usize);
        r.coordinates = if words[3] == 1 {
            Coordinates::Normalized
        } else {
            Coordinates::Texels
        };
        r.filter = if words[4] == 1 {
            Filter::Nearest
        } else {
            Filter::Linear
        };
        let t = encode(r).unwrap();
        assert_eq!(t.texture_words(), &words[5..9]);
        assert_eq!(t.plane_words(), &words[9..11]);
        assert_eq!(t.sampler_words(), &words[11..15]);
        assert_eq!(t.addresses(), [0x100100, 0x100140, 0x100160]);
        cases += 1;
    }
    assert_eq!(cases, 21);
    assert_eq!(core::mem::size_of::<LinearTexture>(), 104);
}

#[test]
fn source_size_and_complete_row_padding_must_fit_before_publication() {
    let pixels = GpuRange::new(0x200000, 4096).unwrap();
    let commands = GpuRange::new(0x100000, 4096).unwrap();
    let mut r = request(1, 4, 64);
    r.pixel_offset = 3840;
    assert!(LinearTexture::new(GPU_ID, pixels, commands, r).is_ok());
    r.surface.stride_bytes = 128;
    assert_eq!(
        LinearTexture::new(GPU_ID, pixels, commands, r),
        Err(Error::Capacity)
    );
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
}

#[test]
fn descriptors_and_sources_must_be_disjoint_aligned_and_within_their_owners() {
    for (descriptor, plane, sampler, pixels) in [
        (257, 320, 352, 256),
        (256, 321, 352, 256),
        (256, 320, 353, 256),
        (256, 320, 352, 257),
        (256, 256, 352, 256),
        (256, 272, 352, 256),
        (256, 320, 256, 256),
        (256, 320, 320, 256),
        (256, 336, 320, 256),
        (4096, 320, 352, 256),
        (256, 4096, 352, 256),
        (256, 320, 4096, 256),
        (usize::MAX, 320, 352, 256),
        (256, usize::MAX, 352, 256),
        (256, 320, usize::MAX, 256),
        (256, 320, 352, usize::MAX),
    ] {
        let mut r = request(16, 16, 64);
        r.descriptor_offset = descriptor;
        r.plane_offset = plane;
        r.sampler_offset = sampler;
        r.pixel_offset = pixels;
        assert!(encode(r).is_err(), "{r:?}");
    }
    for address in [0x100000, 0x101000] {
        assert_eq!(
            LinearTexture::new(
                GPU_ID,
                GpuRange::new(address, 4096).unwrap(),
                GpuRange::new(0x100000, 8192).unwrap(),
                request(16, 16, 64)
            ),
            Err(Error::Invalid)
        );
    }
}

#[test]
fn public_encoder_does_not_grant_private_epochs_or_gpu_revisions() {
    for content in [
        Content::Private { epoch: 0 },
        Content::Private { epoch: 1 },
        Content::Private { epoch: u64::MAX },
    ] {
        let mut r = request(16, 16, 64);
        r.surface.content = content;
        assert_eq!(encode(r), Err(Error::Unsupported));
    }
    for id in [0, 0x08602000, 0x60000002, GPU_ID ^ 1, u32::MAX] {
        assert_eq!(
            LinearTexture::new(
                id,
                GpuRange::new(0x200000, 4096).unwrap(),
                GpuRange::new(0x100000, 4096).unwrap(),
                request(16, 16, 64)
            ),
            Err(Error::Unsupported)
        );
    }
}

#[test]
fn asset_formats_match_the_pinned_component_order_and_full_row_extents() {
    let formats = [Format::Rgba8, Format::Bgra8, Format::Xrgb8, Format::Alpha8];
    let mut count = 0;
    for line in include_str!("../../reference/gpu-texture-asset-formats.hex").lines() {
        let words: Vec<u64> = line
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap())
            .collect();
        assert_eq!(words.len(), 16);
        let mut r = request(words[1] as u32, words[2] as u32, words[3] as usize);
        r.surface.format = formats[words[0] as usize];
        let texture = encode(r).unwrap();
        assert_eq!(texture.texture_words(), &words[6..10]);
        assert_eq!(texture.plane_words(), &words[10..12]);
        assert_eq!(texture.sampler_words(), &words[12..16]);
        r.surface.width = 33;
        if r.surface.format == Format::Alpha8 {
            assert!(encode(r).is_ok());
        } else {
            assert_eq!(encode(r), Err(Error::Invalid));
        }
        count += 1;
    }
    assert_eq!(count, formats.len());
}
