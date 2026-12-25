//! Trusted OGEN shader bundle and native pipeline state. Preparation only:
//! no mapping, MMIO, private-content admission or runtime compiler. The BSP
//! must own an RX mapping and retain it through every referencing submission.
use super::bifrost::{GPU_ID, GpuRange};
use gen_graphics::{
    GraphicsError as Error,
    instance::Pipeline,
    shader::{ABI, Program, Stage, Target},
};

pub const CODE_BYTES: usize = 12 * 1024;
pub const USED_BYTES: usize = (Kind::Blur.offset() + Kind::Blur.code().len()).next_multiple_of(64);
const _: () = assert!(USED_BYTES < CODE_BYTES);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Vertex,
    Geometry,
    Texture,
    Layer,
    Backdrop,
    Glass,
    Blur,
}
// Pack once at compile time. A new optical instruction must not make the next
// shader overlap it; the RX reservation and its safety bound stay unchanged.
const OFFSETS: [usize; 7] = {
    let mut offsets = [0; 7];
    let mut i = 1;
    while i < 7 {
        offsets[i] = (offsets[i - 1] + Kind::ALL[i - 1].code().len()).next_multiple_of(64);
        i += 1;
    }
    offsets
};
impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Vertex,
        Self::Geometry,
        Self::Texture,
        Self::Layer,
        Self::Backdrop,
        Self::Glass,
        Self::Blur,
    ];
    pub const fn from_pipeline(pipeline: Pipeline) -> Self {
        match pipeline {
            Pipeline::Geometry => Self::Geometry,
            Pipeline::Texture => Self::Texture,
            Pipeline::Layer => Self::Layer,
            Pipeline::Glass => Self::Glass,
            Pipeline::Backdrop => Self::Backdrop,
        }
    }
    pub const fn offset(self) -> usize {
        OFFSETS[self as usize]
    }
    pub const fn code(self) -> &'static [u8] {
        match self {
            Self::Vertex => include_bytes!("shaders/ui.vert.bin"),
            Self::Geometry => include_bytes!("shaders/ui.frag.bin"),
            Self::Texture => include_bytes!("shaders/texture.frag.bin"),
            Self::Layer => include_bytes!("shaders/layer.frag.bin"),
            Self::Backdrop => include_bytes!("shaders/backdrop.frag.bin"),
            Self::Glass => include_bytes!("shaders/glass-liquid.frag.bin"),
            Self::Blur => include_bytes!("shaders/blur.frag.bin"),
        }
    }
    pub const fn textures(self) -> usize {
        match self {
            Self::Vertex => 0,
            Self::Backdrop | Self::Glass => 2,
            _ => 1,
        }
    }
    pub const fn uniforms(self) -> usize {
        match self {
            Self::Vertex => 2,
            Self::Layer | Self::Backdrop => 0,
            _ => 1,
        }
    }
    const fn discards(self) -> bool {
        matches!(
            self,
            Self::Geometry | Self::Texture | Self::Layer | Self::Glass
        )
    }
}

/// Caller-supplied code mapping, validated once at cold renderer startup.
pub struct Library {
    code: GpuRange,
    #[cfg(feature = "lab-pixel-readback")]
    public_flat_fragment: bool,
    #[cfg(feature = "lab-pixel-readback")]
    public_late_fragments: bool,
}
impl Library {
    pub fn new(gpu_id: u32, code: GpuRange) -> Result<Self, Error> {
        if gpu_id != GPU_ID {
            return Err(Error::Unsupported);
        }
        code.address(0, CODE_BYTES, 4096)?;
        let target = Target::from_mali_id(gpu_id)?;
        let mut end = 0;
        for kind in Kind::ALL {
            if kind.offset() < end {
                return Err(Error::Invalid);
            }
            code.address(kind.offset(), kind.code().len(), 64)?;
            Program {
                abi: ABI,
                target,
                stage: if kind == Kind::Vertex {
                    Stage::Vertex
                } else {
                    Stage::Fragment
                },
                code: kind.code(),
                entry: 0,
                scratch_bytes: 0,
            }
            .validate(target)?;
            end = kind.offset() + kind.code().len();
        }
        if end.next_multiple_of(64) != USED_BYTES {
            return Err(Error::Invalid);
        }
        #[cfg(feature = "lab-pixel-readback")]
        {
            code.address(USED_BYTES, super::shader_code::CODE.len(), 64)?;
            Program {
                abi: ABI,
                target,
                stage: Stage::Fragment,
                code: super::shader_code::CODE,
                entry: 0,
                scratch_bytes: 0,
            }
            .validate(target)?;
        }
        Ok(Self {
            code,
            #[cfg(feature = "lab-pixel-readback")]
            public_flat_fragment: false,
            #[cfg(feature = "lab-pixel-readback")]
            public_late_fragments: false,
        })
    }
    /// Staging is an exclusive CPU operation before RX ownership, never into
    /// a live shader mapping. Every alignment gap and unused byte is zeroed.
    pub fn stage(&self, out: &mut [u8]) -> Result<(), Error> {
        let out = out.get_mut(..CODE_BYTES).ok_or(Error::Capacity)?;
        out.fill(0);
        for kind in Kind::ALL {
            out[kind.offset()..kind.offset() + kind.code().len()].copy_from_slice(kind.code());
        }
        // The public diagnostic reuses 192 bytes of the existing RX mapping.
        // Production builds retain the zero-filled spare code capacity.
        #[cfg(feature = "lab-pixel-readback")]
        out[USED_BYTES..USED_BYTES + super::shader_code::CODE.len()]
            .copy_from_slice(super::shader_code::CODE);
        Ok(())
    }
    #[cfg(feature = "lab-pixel-readback")]
    pub(crate) fn public_configuration(&self, flat_fragment: bool, late_fragments: bool) -> Self {
        Self {
            code: self.code,
            public_flat_fragment: flat_fragment,
            public_late_fragments: late_fragments,
        }
    }
    pub(super) const fn region(&self) -> GpuRange {
        self.code
    }
    pub fn state(&self, kind: Kind) -> Result<State, Error> {
        #[cfg(feature = "lab-pixel-readback")]
        if self.public_flat_fragment && kind != Kind::Vertex {
            let mut words = core::array::from_fn(|n| super::shader_image::state_word(n).unwrap());
            words[0] = self
                .code
                .address(USED_BYTES, super::shader_code::CODE.len(), 64)?;
            self.public_fragment_properties(&mut words);
            return Ok(State { words, kind });
        }
        let mut words = [0; 10];
        words[0] = self.code.address(kind.offset(), kind.code().len(), 64)?;
        if kind == Kind::Vertex {
            words[1] = (9 << 48) | (8 << 32);
            words[2] = 2;
            words[6] = 0x6000; // native vertex/instance-ID preload
            return Ok(State { words, kind });
        }
        let texture_count = kind.textures() as u64;
        words[1] = (8 << 48) | (texture_count << 16) | texture_count;
        let opaque = kind == Kind::Backdrop;
        words[2] = kind.uniforms() as u64
            | (2 << 8)
            | (1 << 11)
            | (u64::from(kind.discards()) << 16)
            | (u64::from(opaque) << 19)
            | (1 << 20)
            | (1 << 23);
        words[4] = 0xffff_0700_ffff; // always depth compare, no depth/stencil writes
        words[5] = 0x024fff00_024fff00;
        words[6] = 0x80; // fragment coverage preload
        // v6 A+B*C. Straight RGB = D+(S-D)*Sa. Premultiplied RGB and
        // all blended alpha = S+D*(1-Sa). Opaque backdrop replaces D.
        let premultiplied = 0xd32_u64;
        let replace = 0x122_u64;
        let rgb = if opaque {
            replace
        } else if kind == Kind::Layer {
            premultiplied
        } else {
            0x503
        };
        let alpha = if opaque { replace } else { premultiplied };
        let equation = (15 << 28) | (alpha << 12) | rgb;
        words[8] = (equation << 32) | 0xa00 | u64::from(!opaque);
        // Tilebuffer is RGBA8/F32, irrespective of BGRA scanout writeback.
        words[9] = 0x010ed688_00000018 | if opaque { 1 } else { 2 };
        #[cfg(feature = "lab-pixel-readback")]
        self.public_fragment_properties(&mut words);
        Ok(State { words, kind })
    }

    #[cfg(feature = "lab-pixel-readback")]
    fn public_fragment_properties(&self, words: &mut [u64; 10]) {
        if self.public_late_fragments {
            // v6 Renderer Properties: no forward-pixel kill in either
            // direction; defer both pixel kill and Z/S updates to the FS.
            // Depth remains ALWAYS, no Z/S writes. Shader and blend unchanged.
            // This deliberately conservative diagnostic isolates elimination
            // from tiler cache visibility; it is not a permanent tuning option.
            words[2] = (words[2] & !(0x3f << 19)) | (3 << 21) | (3 << 23);
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    words: [u64; 10],
    kind: Kind,
}
impl State {
    pub fn words(&self) -> &[u64] {
        &self.words[..if self.kind == Kind::Vertex { 8 } else { 10 }]
    }
    pub const fn kind(&self) -> Kind {
        self.kind
    }
}

#[cfg(all(test, feature = "lab-pixel-readback"))]
mod public_tests {
    use super::*;

    #[test]
    fn deferred_fragment_tests_only_change_kill_and_update_fields() {
        let library = Library::new(GPU_ID, GpuRange::new(0x200000, CODE_BYTES).unwrap()).unwrap();
        for flat in [false, true] {
            let baseline = library.public_configuration(flat, false);
            let candidate = library.public_configuration(flat, true);
            for kind in Kind::ALL {
                let before = baseline.state(kind).unwrap();
                let after = candidate.state(kind).unwrap();
                for (n, (&a, &b)) in before.words().iter().zip(after.words()).enumerate() {
                    if kind == Kind::Vertex || n != 2 {
                        assert_eq!(a, b, "{kind:?} word {n}");
                    } else {
                        assert_eq!(a & !(0x3f << 19), b & !(0x3f << 19));
                        assert_eq!((b >> 19) & 3, 0, "no forward-pixel elimination");
                        assert_eq!((b >> 21) & 3, 3, "late pixel kill");
                        assert_eq!((b >> 23) & 3, 3, "late Z/S update");
                    }
                }
            }
        }
    }
}
