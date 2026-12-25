//! Boot-only fixed shader test; never an application/compositor enable switch.
use super::gpu_events::Owner;
use gen_boot::Region;
use ogen_t40_port::gpu::{
    arena::Memory,
    dma::Report,
    dma_image::Image,
    memory,
    polarity::Line,
    power::Counter,
    shader,
    shader_code::{self, Arena},
};
pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_SHADER") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
pub const SAMPLED: bool = match option_env!("OGEN_T40_GPU_SAMPLED") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
pub const EFFECTS: bool = match option_env!("OGEN_T40_GPU_EFFECTS") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
pub const MATERIALS: bool = match option_env!("OGEN_T40_GPU_MATERIALS") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
pub const VERTEX: bool = match option_env!("OGEN_T40_GPU_VERTEX") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
pub const RASTER: bool = match option_env!("OGEN_T40_GPU_RASTER") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
const KIND: shader_code::Kind = if RASTER {
    shader_code::Kind::Raster
} else if VERTEX {
    shader_code::Kind::Vertex
} else if MATERIALS {
    shader_code::Kind::Materials
} else if EFFECTS {
    shader_code::Kind::Effects
} else if SAMPLED {
    shader_code::Kind::Sampled
} else {
    shader_code::Kind::Flat
};
pub const BYTES: usize = KIND.bytes();
#[used]
static MODE: &[u8] = if RASTER {
    b"OGEN_NATIVE_GPU_COMPOSITOR_RASTER_PROBE_V2"
} else if VERTEX {
    b"OGEN_NATIVE_GPU_COMPOSITOR_VERTEX_PROBE_V1"
} else if MATERIALS {
    b"OGEN_NATIVE_GPU_COMPOSITOR_MATERIALS_PROBE_V1"
} else if EFFECTS {
    b"OGEN_NATIVE_GPU_COMPOSITOR_EFFECTS_PROBE_V1"
} else if SAMPLED {
    b"OGEN_NATIVE_GPU_SAMPLED_SHADER_PROBE_V1"
} else if ENABLED {
    b"OGEN_NATIVE_GPU_FLAT_SHADER_PROBE_V1"
} else {
    b"OGEN_NATIVE_GPU_SHADER_DISABLED_V1"
};
static OWNER: Owner = if RASTER {
    Owner::new_raster()
} else if VERTEX {
    Owner::new_vertex()
} else {
    Owner::new(Line::Job)
};
static RETIRED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static mut CLAIM: Option<Arena> = None;
pub fn marker() {
    core::hint::black_box(MODE);
}
pub fn safe_to_close() -> bool {
    !ENABLED || (OWNER.safe_to_close() && RETIRED.load(core::sync::atomic::Ordering::Acquire))
}
pub fn interrupt(id: u32) -> bool {
    ENABLED && OWNER.interrupt(id)
}
pub fn reserve(
    owner: Region,
    occupied: impl IntoIterator<Item = Region>,
) -> Result<(), &'static str> {
    if ENABLED {
        let claim = Arena::claim_kind(owner, occupied, KIND)
            .map_err(|_| "GPU shader arena conflicts with firmware or OS")?;
        unsafe {
            CLAIM = Some(claim);
        }
    }
    Ok(())
}
pub fn run(
    bus: &mut impl memory::Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
) -> Report {
    let claim = {
        let _guard = crate::scheduler::InterruptGuard::new();
        unsafe { core::ptr::replace(&raw mut CLAIM, None) }
    };
    let Some(claim) = claim else {
        return Report::denied();
    };
    let mut ram = super::gpu_memory::Ram::<{ shader_code::BASE }, { BYTES / 8 }>;
    let Ok(mut code) = shader_code::Image::prepare(claim, &mut ram, 0x60a00002) else {
        return Report::denied();
    };
    let result = OWNER.run(|witness| {
        let result = shader::run(bus, clock, image, &mut code, hz, witness);
        let passed = result.passed();
        (result, passed)
    });
    let Some(result) = result else {
        return Report::denied();
    };
    RETIRED.store(
        result.baseline.safe_to_close() && result.fragment.is_none_or(Report::safe_to_close),
        core::sync::atomic::Ordering::Release,
    );
    if let Some(fragment) = result.fragment {
        super::gpu_dma::record(
            0x2e0,
            if RASTER {
                7
            } else if VERTEX {
                5
            } else if MATERIALS {
                4
            } else if EFFECTS {
                3
            } else if SAMPLED {
                2
            } else {
                1
            },
            fragment,
        );
    }
    super::trace::record(0x2e9, shader_code::CODE_PA, shader_code::CODE_VA);
    super::trace::record(
        0x2ea,
        BYTES as u64,
        result.code_unchanged.map_or(u64::MAX, u64::from),
    );
    super::trace::record(
        0x2eb,
        KIND.code_bytes() as u64,
        if RASTER {
            323
        } else if VERTEX {
            12
        } else {
            536
        },
    );
    super::trace::record(
        0x2ec,
        if RASTER {
            (19 << 48) | (17 << 32) | (128 << 16) | 256
        } else if VERTEX {
            (4 << 48) | (9 << 32) | (144 << 16) | 256
        } else {
            (17 << 48) | (17 << 32) | (128 << 16) | 256
        },
        if RASTER {
            (4 << 48) | (9 << 32) | (144 << 16)
        } else if VERTEX {
            (8 << 48) | (9 << 32) | (144 << 16) | 1024
        } else {
            (13 << 48) | (19 << 32) | (64 << 16) | 2496
        },
    );
    if KIND.has_source() {
        super::trace::record(0x2ed, shader_code::DATA_PA, shader_code::DATA_VA);
    }
    if EFFECTS {
        super::trace::record(
            0x2ee,
            1,
            (u64::from(image.comparison_max_error()) << 32) | 247,
        );
    }
    if MATERIALS {
        super::trace::record(
            0x2ef,
            1,
            (u64::from(image.comparison_max_error()) << 32) | 536,
        );
    }
    if VERTEX {
        super::trace::record(
            0x2f0,
            1,
            ogen_t40_port::gpu::vertex_image::VERTICES as u64 * 9 * 4,
        );
    }
    if RASTER {
        super::trace::record(
            0x2f1,
            2,
            ((ogen_t40_port::gpu::raster_image::HEAP_BYTES as u64) << 32) | 144,
        );
        let [bottom, top] = result.heap_cursors.unwrap_or([u64::MAX; 2]);
        super::trace::record(0x2f2, bottom, top);
    }
    result.baseline
}
