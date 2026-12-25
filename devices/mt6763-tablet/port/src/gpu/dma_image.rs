//! Fixed diagnostic tables + three trusted jobs. No free GPU address.
use super::{
    arena::{self, Error, Memory},
    clear_image,
    fault_case::Case,
};
use gen_boot::Region;
pub const BASE: u64 = 0x48010000;
pub const BYTES: usize = 32 * 1024;
pub const WORDS: usize = BYTES / 8;
pub const ROOT: u64 = BASE + 4096;
pub const JOB_VA: u64 = 0x100000;
pub const RESULT_VA: u64 = 0x102000;
pub const JOBS: usize = 3;
const PAGE_WORDS: usize = 512;
const RESULT_PAGE: usize = 6 * PAGE_WORDS;
// Legacy read + write + NX, MEMATTR index 3 (0x88, implementation-defined).
// CPU is explicitly NC; GPU visibility still requires completed cache flushes.
const LEAF: u64 = (1 << 54) | 0xcd;
pub struct Arena {
    _private: (),
}
impl Arena {
    pub fn claim(owner: Region, occupied: impl IntoIterator<Item = Region>) -> Result<Self, Error> {
        arena::validate_claim(owner, occupied, BASE, BYTES)?;
        Ok(Self { _private: () })
    }
}
pub struct Image<'a, M: Memory> {
    memory: &'a mut M,
    values: [u64; 2],
    clear: Option<clear_image::Batch>,
    fault: Option<Case>,
    shader: Option<super::shader_code::Kind>,
    raster: Option<super::raster_image::Batch>,
    scanout: Option<super::scanout_image::Batch>,
    stream: bool,
    pixel_error: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub byte_offset: u32,
    pub expected: u64,
    pub observed: u64,
}
impl<'a, M: Memory> Image<'a, M> {
    pub fn prepare(_claim: Arena, memory: &'a mut M, public_nonce: u64) -> Result<Self, Error> {
        if memory.base() != BASE || memory.words() != WORDS {
            return Err(Error::Bounds);
        }
        let mut image = Self {
            memory,
            clear: None,
            fault: None,
            shader: None,
            raster: None,
            scanout: None,
            stream: false,
            pixel_error: 0,
            values: [
                public_nonce ^ 0x4f47454e_47505531,
                public_nonce.rotate_left(29) ^ 0xb8aabacc_1f2e3d4c,
            ],
        };
        for index in 0..WORDS {
            image.memory.write(index, image.expected(index, 0))?;
        }
        image.memory.publish();
        image.verify(0)?;
        Ok(image)
    }
    /// Only the controller calls this after a fully verified DMA retirement.
    pub(super) fn prepare_clear(&mut self) -> Result<(), Error> {
        if self.clear.is_some() || self.fault.is_some() {
            return Err(Error::Changed);
        }
        let values = clear_image::colors(self.values[0]);
        let batch = clear_image::Batch::new(values).map_err(|_| Error::Bounds)?;
        self.values = values;
        self.clear = Some(batch);
        for index in 0..WORDS {
            self.memory.write(index, self.expected(index, 0))?;
        }
        self.memory.publish();
        self.verify(0)
    }
    /// A separate controller calls this only after both baseline batches have
    /// retired, and after claiming and checking the public spare's tables.
    pub(super) fn prepare_scanout(&mut self) -> Result<(), Error> {
        if self.clear.is_none()
            || self.fault.is_some()
            || self.shader.is_some()
            || self.scanout.is_some()
        {
            return Err(Error::Changed);
        }
        self.scanout = Some(super::scanout_image::Batch::new()?);
        self.clear = None;
        self.values = [0; 2];
        self.republish()
    }
    pub(super) fn scanout(&self) -> bool {
        self.scanout.is_some()
    }
    /// Cold transition after scanout qualification and complete DMA retirement.
    /// The six output tables remain immutable for the entire live AS session.
    pub(super) fn prepare_stream(&mut self) -> Result<(), Error> {
        if !self.scanout() || self.stream || self.fault.is_some() || self.shader.is_some() {
            return Err(Error::Changed);
        }
        self.stream = true;
        self.republish()
    }
    /// The persistent owner calls only after its preceding Frame published
    /// both memory fences. Do not rewrite roots or mutable pixel pages here.
    pub(super) fn stream_commands(&mut self, output: usize, colors: [u32; 2]) -> Result<(), Error> {
        if !self.stream {
            return Err(Error::Changed);
        }
        self.scanout = Some(super::scanout_image::Batch::for_output(output, colors)?);
        for index in 5 * PAGE_WORDS..6 * PAGE_WORDS {
            self.memory.write(index, self.expected(index, 0))?;
        }
        self.memory.publish();
        Ok(())
    }
    /// Only after the baseline batch's complete retirement and code validation.
    pub(super) fn prepare_shader(&mut self, kind: super::shader_code::Kind) -> Result<(), Error> {
        if self.clear.is_some() || self.fault.is_some() || self.shader.is_some() {
            return Err(Error::Changed);
        }
        let batch = clear_image::Batch::new([super::shader_image::CLEAR; 2])
            .and_then(clear_image::Batch::with_shader)
            .map_err(|_| Error::Bounds)?;
        self.values = match kind {
            super::shader_code::Kind::Flat => [super::shader_image::COLOR; 2],
            super::shader_code::Kind::Sampled => super::sampled_image::first_words(),
            super::shader_code::Kind::Effects => super::effects_image::first_words(),
            super::shader_code::Kind::Materials => super::materials_image::first_words(),
            super::shader_code::Kind::Vertex => super::vertex_image::first_words(),
            super::shader_code::Kind::Raster => super::raster_image::first_words(),
        };
        self.raster = if kind == super::shader_code::Kind::Raster {
            Some(super::raster_image::Batch::new().map_err(|_| Error::Bounds)?)
        } else {
            None
        };
        self.clear = (!matches!(
            kind,
            super::shader_code::Kind::Vertex | super::shader_code::Kind::Raster
        ))
        .then_some(batch);
        self.shader = Some(kind);
        self.republish()
    }
    pub(super) fn vertex(&self) -> bool {
        matches!(
            self.shader,
            Some(super::shader_code::Kind::Vertex | super::shader_code::Kind::Raster)
        )
    }
    pub(super) fn raster(&self) -> bool {
        self.raster.is_some()
    }
    pub(super) fn job(&self, index: usize) -> (super::job_event::Slot, u64) {
        if self.raster() {
            (
                super::raster_image::slot(index),
                super::raster_image::HEADS[index],
            )
        } else if self.vertex() {
            (
                super::vertex_image::slot(index),
                super::vertex_image::HEADS[index],
            )
        } else {
            (super::job_event::Slot::Fragment, JOB_VA + index as u64 * 64)
        }
    }
    /// Controller-only transition after proven DMA retirement. Fault probes
    /// never reuse a pixel batch or expose any additional leaf/physical page.
    pub(super) fn prepare_fault(&mut self, case: Case) -> Result<(), Error> {
        if self.clear.is_some()
            || !matches!(
                (self.fault, case),
                (None, Case::Unmapped) | (Some(Case::Unmapped), Case::ReadOnly)
            )
        {
            return Err(Error::Changed);
        }
        self.fault = Some(case);
        self.republish()
    }
    pub(super) fn prepare_dma_after_fault(&mut self) -> Result<(), Error> {
        if self.fault != Some(Case::ReadOnly) || self.clear.is_some() {
            return Err(Error::Changed);
        }
        self.fault = None;
        self.republish()
    }
    fn republish(&mut self) -> Result<(), Error> {
        for index in 0..WORDS {
            self.memory.write(index, self.expected(index, 0))?;
        }
        self.memory.publish();
        self.verify(0)
    }
    pub(super) fn fault_header(&mut self) -> Result<[u64; 2], Error> {
        self.memory.publish();
        Ok([
            self.memory.read(5 * PAGE_WORDS)?,
            self.memory.read(5 * PAGE_WORDS + 1)?,
        ])
    }
    pub(super) fn inspect_fault(&mut self) -> Result<Option<Mismatch>, Error> {
        let case = self.fault.ok_or(Error::Changed)?;
        self.memory.publish();
        let header = self.fault_header()?;
        // An MMU-terminated job may leave both header words unchanged (MMU-03).
        // This is NOT a completion proof: the controller independently requires
        // the fresh MMU event, exact fault, terminal JS status, ACK and AS drain.
        // If a writeback exists, only the terminal header and exact VA are valid.
        let terminal = matches!(header[0], 4 | 0x43);
        if header[0] != 0 && !terminal {
            return Ok(Some(Mismatch {
                byte_offset: (5 * PAGE_WORDS * 8) as u32,
                expected: 4,
                observed: header[0],
            }));
        }
        if header[1] != 0 && !(terminal && header[1] == case.address()) {
            return Ok(Some(Mismatch {
                byte_offset: ((5 * PAGE_WORDS + 1) * 8) as u32,
                expected: 0,
                observed: header[1],
            }));
        }
        for index in 0..WORDS {
            let observed = self.memory.read(index)?;
            // The two hardware-owned header words are checked separately from
            // untouched data/tables. No other descriptor/padding change is valid.
            let expected = if index == 5 * PAGE_WORDS || index == 5 * PAGE_WORDS + 1 {
                header[index - 5 * PAGE_WORDS]
            } else {
                self.expected(index, 0)
            };
            if observed != expected {
                return Ok(Some(Mismatch {
                    byte_offset: (index * 8) as u32,
                    expected,
                    observed,
                }));
            }
        }
        Ok(None)
    }
    pub(super) fn verify(&mut self, completed: usize) -> Result<(), Error> {
        if self.inspect(completed)?.is_some() {
            return Err(Error::Changed);
        }
        Ok(())
    }
    pub(super) fn inspect(&mut self, completed: usize) -> Result<Option<Mismatch>, Error> {
        if completed > JOBS {
            return Err(Error::Bounds);
        }
        self.memory.publish();
        for index in 0..WORDS {
            let observed = self.memory.read(index)?;
            let expected = self.expected(index, completed);
            if observed != expected {
                if self.shader == Some(super::shader_code::Kind::Effects)
                    && (RESULT_PAGE..RESULT_PAGE + PAGE_WORDS).contains(&index)
                    && let Some(delta) = super::effects_image::blur_error(
                        index - RESULT_PAGE,
                        completed,
                        expected,
                        observed,
                    )
                {
                    self.pixel_error = self.pixel_error.max(delta);
                    continue;
                }
                if self.shader == Some(super::shader_code::Kind::Materials)
                    && (RESULT_PAGE..RESULT_PAGE + PAGE_WORDS).contains(&index)
                    && let Some(delta) = super::materials_image::pixel_error(
                        index - RESULT_PAGE,
                        completed,
                        expected,
                        observed,
                    )
                {
                    self.pixel_error = self.pixel_error.max(delta);
                    continue;
                }
                return Ok(Some(Mismatch {
                    byte_offset: (index * 8) as u32,
                    expected,
                    observed,
                }));
            }
        }
        Ok(None)
    }
    pub(super) fn results(&mut self) -> Result<[u64; 2], Error> {
        // The scanout controller separately inspects the whole external output
        // only after this command arena and its DMA retirement are verified.
        if self.scanout() {
            return Ok([0; 2]);
        }
        self.memory.publish();
        let offsets = if self.raster() {
            [
                super::raster_image::OFFSET / 8,
                (super::raster_image::OFFSET + super::raster_image::STRIDE * 6 + 16) / 8,
            ]
        } else if self.vertex() {
            super::vertex_image::OFFSETS.map(|n| n / 8)
        } else if self.clear.is_some() {
            clear_image::OFFSETS.map(|n| n / 8)
        } else {
            [0, 1]
        };
        Ok([
            self.memory.read(RESULT_PAGE + offsets[0])?,
            self.memory.read(RESULT_PAGE + offsets[1])?,
        ])
    }
    pub fn expected_results(&self) -> [u64; 2] {
        self.values
    }
    pub fn comparison_max_error(&self) -> u8 {
        self.pixel_error
    }
    pub(super) fn results_match(&self, observed: [u64; 2]) -> bool {
        if self.shader == Some(super::shader_code::Kind::Materials) {
            (0..2).all(|i| {
                super::materials_image::pixel_error(
                    clear_image::OFFSETS[i] / 8,
                    3,
                    self.values[i],
                    observed[i],
                )
                .is_some()
            })
        } else if self.shader == Some(super::shader_code::Kind::Effects) {
            observed[0] == self.values[0]
                && super::effects_image::blur_error(
                    clear_image::OFFSETS[1] / 8,
                    3,
                    self.values[1],
                    observed[1],
                )
                .is_some()
        } else {
            observed == self.values
        }
    }
    fn expected(&self, index: usize, completed: usize) -> u64 {
        let page = index / PAGE_WORDS;
        let within = index % PAGE_WORDS;
        match page {
            3 if self.stream && (2..8).contains(&within) => {
                super::stream_image::TABLES[within - 2] | 3
            }
            3 if self.scanout() && matches!(within, 2 | 3) => {
                super::scanout_image::TABLES[within - 2] | 3
            }
            5 if self.raster() => self
                .raster
                .as_ref()
                .unwrap()
                .command(within, completed)
                .unwrap(),
            6 if self.raster() => super::raster_image::result_word(within, completed),
            5 if self.vertex() => super::vertex_image::command(within, completed).unwrap(),
            6 if self.vertex() => super::vertex_image::result_word(within, completed),
            1..=3 if within == 0 => (BASE + (page as u64 + 1) * 4096) | 3,
            4 if within == 256 => (BASE + 5 * 4096) | LEAF,
            4 if within == 258 => {
                (BASE + 6 * 4096)
                    | if self.fault == Some(Case::ReadOnly) {
                        LEAF & !128
                    } else {
                        LEAF
                    }
            }
            4 if within == 259 && self.shader.is_some() => super::shader_code::LEAF,
            4 if self.raster()
                && (260..256 + super::raster_image::HEAP_END_PAGE).contains(&within) =>
            {
                (super::raster_image::VARYINGS_PA + (within as u64 - 260) * 4096) | LEAF
            }
            4 if within == 257
                && self
                    .shader
                    .is_some_and(super::shader_code::Kind::has_source) =>
            {
                super::shader_code::DATA_LEAF
            }
            1..=4 => arena::INVALID,
            5 if within < JOBS * 8 => {
                let job = within / 8;
                if let Some(case) = self.fault {
                    return if job == 0 {
                        match within {
                            2 => 0x10805,
                            4 => case.address(),
                            5 => 7,
                            6 => self.values[0],
                            _ => 0,
                        }
                    } else {
                        0
                    };
                }
                match within % 8 {
                    0 => u64::from(completed > job),
                    2 => {
                        (((job + 1) as u64) << 16)
                            | 0x800
                            | if job == 0 {
                                3
                            } else if self.clear.is_some() || self.scanout() {
                                19
                            } else {
                                5
                            }
                    }
                    4..=7 if job > 0 && self.scanout() => self
                        .scanout
                        .as_ref()
                        .and_then(|b| b.fragment_word(job - 1, within % 8 - 4))
                        .unwrap_or(0),
                    4..=7 if job > 0 && self.clear.is_some() => self
                        .clear
                        .as_ref()
                        .and_then(|b| b.fragment_word(job - 1, within % 8 - 4))
                        .unwrap_or(0),
                    4 if job > 0 => RESULT_VA + (job as u64 - 1) * 8,
                    5 if job > 0 => 7,
                    6 if job > 0 => self.values[job - 1],
                    _ => 0,
                }
            }
            6 if within < 2 && self.clear.is_none() && !self.scanout() => {
                if self.fault.is_none() && completed > within + 1 {
                    self.values[within]
                } else {
                    !self.values[within]
                }
            }
            _ => {
                let guard = 0x4f47454e_444d4100 ^ index as u64;
                let special = if let Some(scanout) = &self.scanout {
                    if page == 5 {
                        scanout.descriptor_word(within)
                    } else {
                        None
                    }
                } else if let Some(clear) = &self.clear {
                    match page {
                        5 => clear.descriptor_word(within).or_else(|| {
                            self.shader
                                .and_then(|kind| super::shader_image::word(within, kind))
                        }),
                        6 if self.shader == Some(super::shader_code::Kind::Sampled) => {
                            clear_image::pixel_word_with(
                                within,
                                completed,
                                guard,
                                super::sampled_image::pixel,
                            )
                        }
                        6 if self.shader == Some(super::shader_code::Kind::Effects) => {
                            clear_image::pixel_word_with(
                                within,
                                completed,
                                guard,
                                super::effects_image::pixel,
                            )
                        }
                        6 if self.shader == Some(super::shader_code::Kind::Materials) => {
                            clear_image::pixel_word_with(
                                within,
                                completed,
                                guard,
                                super::materials_image::pixel,
                            )
                        }
                        6 => clear_image::pixel_word(within, self.values, completed, guard),
                        _ => None,
                    }
                } else {
                    None
                };
                special.unwrap_or(guard)
            }
        }
    }
    // No Drop wipe: a possibly active device retains these pages until reset.
}
