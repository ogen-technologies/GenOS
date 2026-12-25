use gen_graphics::{GraphicsError, MAX_COMMANDS, resources::Content};
use ogen_t40_port::gpu::bifrost::{self, GPU_ID, GpuRange, geometry, raster, tiler, varyings};

#[test]
fn native_vertex_jobs_match_pinned_xml_for_every_batch_size() {
    use bifrost::vertex;
    for row in include_str!("../../reference/gpu-quad-vertex.hex").lines() {
        let words: Vec<_> = row
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap())
            .collect();
        assert_eq!(words.len(), 25);
        let count = words[0] as usize;
        let input = geometry::QuadInputs::new(
            GPU_ID,
            range(0x200000, 1024 * 1024),
            range(0x100000, 4096),
            geometry::QuadRequest {
                count,
                content: Content::Public,
                corners_offset: 0,
                instances_offset: 64,
                attributes_offset: 1280,
                buffers_offset: 1344,
            },
        )
        .unwrap();
        let output = outputs(output_request(count)).unwrap();
        let request = vertex::Request {
            job_offset: 0,
            renderer_offset: 640,
            uniform_offset: 768,
            thread_storage_offset: 896,
            job_index: 1,
        };
        let job =
            vertex::Job::new(GPU_ID, range(0x100000, 4096), &input, &output, request).unwrap();
        assert_eq!(job.words(), &words[1..]);
        assert_eq!(job.address(), 0x100000);
        for bad in [
            vertex::Request {
                job_index: 0,
                ..request
            },
            vertex::Request {
                job_offset: 1,
                ..request
            },
            vertex::Request {
                renderer_offset: 128,
                ..request
            },
            vertex::Request {
                uniform_offset: 1208,
                ..request
            }, // second UBO overlaps varying buffers
            vertex::Request {
                thread_storage_offset: 1344,
                ..request
            },
            vertex::Request {
                job_offset: usize::MAX,
                ..request
            },
        ] {
            assert!(vertex::Job::new(GPU_ID, range(0x100000, 4096), &input, &output, bad).is_err());
        }
        assert!(
            vertex::Job::new(GPU_ID ^ 1, range(0x100000, 4096), &input, &output, request).is_err()
        );
    }
    assert_eq!(core::mem::size_of::<vertex::Job>(), 200);
}

fn range(at: u64, size: usize) -> GpuRange {
    GpuRange::new(at, size).unwrap()
}
fn inputs(count: usize) -> geometry::QuadInputs {
    geometry::QuadInputs::new(
        GPU_ID,
        range(0x200000, 1024 * 1024),
        range(0x100000, 4096),
        geometry::QuadRequest {
            count,
            content: Content::Public,
            corners_offset: 0,
            instances_offset: 64,
            attributes_offset: 896,
            buffers_offset: 960,
        },
    )
    .unwrap()
}
fn output_request(count: usize) -> varyings::QuadRequest {
    varyings::QuadRequest {
        count,
        content: Content::Public,
        positions_offset: 0,
        varyings_offset: count * 64,
        vertex_attributes_offset: 1024,
        fragment_attributes_offset: 1152,
        buffers_offset: 1216,
    }
}
fn outputs(r: varyings::QuadRequest) -> Result<varyings::QuadOutputs, GraphicsError> {
    varyings::QuadOutputs::new(
        GPU_ID,
        range(0x300000, 8 * 1024 * 1024),
        range(0x100000, 4096),
        r,
    )
}
fn workspace() -> tiler::Workspace {
    tiler::Workspace::new(
        GPU_ID,
        tiler::TILER_FEATURES,
        range(0xa00000, 16384),
        range(0x900000, 4096),
        tiler::WorkspaceRequest {
            width: 19,
            height: 17,
            content: Content::Public,
            heap_offset: 0,
            heap_bytes: 16384,
            heap_descriptor_offset: 0,
            context_offset: 64,
        },
    )
    .unwrap()
}
fn request() -> raster::QuadRequest {
    raster::QuadRequest {
        job_offset: 0,
        viewport_offset: 512,
        renderer_offset: 640,
        uniform_offset: 768,
        texture_offset: 800,
        sampler_offset: 832,
        thread_storage_offset: 896,
        job_index: 2,
    }
}

#[test]
fn varying_and_tiler_words_match_independent_xml_for_all_scene_counts() {
    for row in include_str!("../../reference/gpu-quad-raster.hex").lines() {
        let w: Vec<_> = row
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap())
            .collect();
        assert_eq!(w.len(), 60);
        let n = w[0] as usize;
        let o = outputs(output_request(n)).unwrap();
        assert_eq!(o.vertex_attributes(), &w[1..10]);
        assert_eq!(o.fragment_attributes(), &w[10..18]);
        assert_eq!(o.buffers(), &w[18..24]);
        // Put input descriptors in a disjoint part of the same command owner.
        let i = geometry::QuadInputs::new(
            GPU_ID,
            range(0x200000, 1024 * 1024),
            range(0x100000, 4096),
            geometry::QuadRequest {
                count: n,
                content: Content::Public,
                corners_offset: 0,
                instances_offset: 64,
                attributes_offset: 1280,
                buffers_offset: 1344,
            },
        )
        .unwrap();
        let j = raster::QuadJob::new(
            GPU_ID,
            range(0x100000, 4096),
            &i,
            &o,
            &workspace(),
            request(),
        )
        .unwrap();
        assert_eq!(j.words(), &w[24..56]);
        assert_eq!(j.viewport_words(), &w[56..]);
        assert_eq!(j.address(), 0x100000);
        assert_eq!(o.positions(), 0x300000);
        assert_eq!(o.count(), n);
        assert_eq!(i.count(), n);
    }
    assert_eq!(core::mem::size_of::<varyings::QuadOutputs>(), 224);
    assert_eq!(core::mem::size_of::<raster::QuadJob>(), 296);
}

#[test]
fn invalid_counts_content_overlaps_and_range_ends_cannot_reach_a_job() {
    for n in [0, MAX_COMMANDS + 1, usize::MAX] {
        assert!(
            outputs(varyings::QuadRequest {
                count: n,
                ..output_request(1)
            })
            .is_err()
        );
    }
    for (p, v, a, f, b) in [
        (1, 64, 1024, 1152, 1216),
        (0, 63, 1024, 1152, 1216),
        (0, 0, 1024, 1152, 1216),
        (0, 64, 1025, 1152, 1216),
        (0, 64, 1024, 1088, 1216),
        (0, 64, 1024, 1152, 1152),
        (0, 64, 1024, 1152, 1217),
        (usize::MAX, 64, 1024, 1152, 1216),
        (0, usize::MAX, 1024, 1152, 1216),
        (0, 64, 4096, 1152, 1216),
        (0, 64, 1024, 4096, 1216),
        (0, 64, 1024, 1152, 4096),
        (0, 8 * 1024 * 1024, 1024, 1152, 1216),
    ] {
        assert!(
            outputs(varyings::QuadRequest {
                positions_offset: p,
                varyings_offset: v,
                vertex_attributes_offset: a,
                fragment_attributes_offset: f,
                buffers_offset: b,
                ..output_request(1)
            })
            .is_err()
        );
    }
    for epoch in [0, 1, u64::MAX] {
        assert!(
            outputs(varyings::QuadRequest {
                content: Content::Private { epoch },
                ..output_request(1)
            })
            .is_err()
        );
    }
    let o = outputs(output_request(1)).unwrap();
    // The input buffers occupy the requested thread storage: fail before encoding.
    assert!(
        raster::QuadJob::new(
            GPU_ID,
            range(0x100000, 4096),
            &inputs(1),
            &o,
            &workspace(),
            request()
        )
        .is_err()
    );
    assert!(
        raster::QuadJob::new(
            GPU_ID,
            range(0x100000, 4096),
            &inputs(2),
            &o,
            &workspace(),
            request()
        )
        .is_err()
    );
    let owner = range(0x300000, 4096);
    assert!(varyings::QuadOutputs::new(GPU_ID, owner, owner, output_request(1)).is_err());
    assert!(
        varyings::QuadOutputs::new(GPU_ID ^ 1, owner, range(0x100000, 4096), output_request(1))
            .is_err()
    );
}

#[test]
fn framebuffer_link_requires_the_same_extent_and_no_preframe_alias() {
    use gen_graphics::resources::{Format, SurfaceDescriptor};
    let request = bifrost::ClearRequest {
        surface: SurfaceDescriptor {
            width: 19,
            height: 17,
            stride_bytes: 128,
            format: Format::Rgba8,
            content: Content::Public,
        },
        pixel_offset: 0,
        framebuffer_offset: 0,
        sample_offset: 256,
        rgba8: 0xff00ff00,
    };
    let fb = bifrost::ClearFramebuffer::new(
        GPU_ID,
        range(0x300000, 4096),
        range(0x100000, 4096),
        request,
    )
    .unwrap();
    let linked = fb.with_tiler(&workspace()).unwrap();
    assert_eq!(linked.words()[7], 0x900040);
    let mut r = request;
    r.surface.width = 18;
    let wrong =
        bifrost::ClearFramebuffer::new(GPU_ID, range(0x300000, 4096), range(0x100000, 4096), r)
            .unwrap();
    assert_eq!(wrong.with_tiler(&workspace()), Err(GraphicsError::Invalid));
}
