//! Native scene admission before any descriptor publication or GPU work.
//! Borrows the OS scene and immutable BSP resource catalogue. No framebuffer,
//! instance vector, allocation, MMIO or application-supplied address is created.
use super::bifrost::{GpuRange, permits_content};
use gen_graphics::{
    Command, Draw, GlyphMap, GraphicsError as Error, ImageId, MAX_COMMANDS, Primitive, Rect,
    SceneFrame,
    batch::{Batches, Step, texture_key},
    instance::{BYTES, Instance},
    resources::{Content, Format, SurfaceDescriptor},
};

pub mod assets;
pub mod device;
pub mod layout;
pub mod packets;
pub mod run;
pub mod space;
#[cfg(test)]
mod verification;

pub const TEXTURES: usize = 48;
pub const BATCH: usize = 256;
pub const MAX_INSTANCES: usize = MAX_COMMANDS + 64;

/// An already owned and mapped resource, never a request to create a mapping.
#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pixels: GpuRange,
    address: u64,
    offset: usize,
    bytes: usize,
    surface: SurfaceDescriptor,
    logical: [u32; 2],
}

#[cfg(test)]
mod optical_source_tests {
    use super::*;

    #[test]
    fn both_optical_sources_check_epoch_aliases_and_quality_resolution() {
        let mut bindings = [None; TEXTURES];
        for (id, address) in [
            (0, 0x100000),
            (6, 0x200000),
            (3, 0x300000),
            (19, 0x400000),
            (35, 0x500000),
        ] {
            bindings[id] = Some(
                Binding::new(
                    GpuRange::new(address, 0x10000).unwrap(),
                    0,
                    SurfaceDescriptor {
                        width: 64,
                        height: 64,
                        stride_bytes: 256,
                        format: Format::Rgba8,
                        content: Content::Private { epoch: 7 },
                    },
                    [64, 64],
                )
                .unwrap(),
            );
        }
        let mut commands = [Command::EMPTY; 2];
        let mut frame = SceneFrame::new(&mut commands, 7);
        frame.push(Command::EMPTY);
        frame.push(Command::Draw(Draw {
            primitive: Primitive::Glass,
            image: ImageId::SCENE,
            bounds: Rect::new(4, 4, 56, 56),
            clip: Rect::new(0, 0, 64, 64),
            source: Rect::new(4, 4, 56, 56),
            alpha: 255,
            parameters: [
                28,
                4096,
                9,
                85,
                32,
                gen_graphics::glass::sampling(ImageId::MODAL, 24),
            ],
            ..Draw::default()
        }));
        let font = GlyphMap::default();
        let capacity = Demand {
            draw_batches: 1,
            passes: 1,
            instances: 1,
            instance_bytes: 88,
            vertex_bytes: 576,
        };
        for divisor in [4, 8, 16] {
            assert!(
                Plan::validate(&frame, &bindings, &font, 7, divisor, capacity, Some(7)).is_ok()
            );
            for key in [6, texture_key(ImageId::MODAL, divisor).unwrap()] {
                let original = bindings[key].unwrap();
                bindings[key] = bindings[0];
                assert!(
                    Plan::validate(&frame, &bindings, &font, 7, divisor, capacity, Some(7))
                        .is_err()
                );
                let mut stale = original;
                stale.surface.content = Content::Private { epoch: 6 };
                bindings[key] = Some(stale);
                assert!(
                    Plan::validate(&frame, &bindings, &font, 7, divisor, capacity, Some(7))
                        .is_err()
                );
                bindings[key] = Some(original);
            }
        }
        assert!(Plan::validate(&frame, &bindings, &font, 8, 4, capacity, Some(8)).is_err());
    }
}
impl Binding {
    pub fn new(
        pixels: GpuRange,
        offset: usize,
        surface: SurfaceDescriptor,
        logical: [u32; 2],
    ) -> Result<Self, Error> {
        if logical.iter().any(|n| !(1..=4096).contains(n)) {
            return Err(Error::Invalid);
        }
        let bytes = surface.bytes(4096)?;
        if !surface.stride_bytes.is_multiple_of(64) {
            return Err(Error::Invalid);
        }
        let address = pixels.address(offset, bytes, 64)?;
        Ok(Self {
            pixels,
            address,
            offset,
            bytes,
            surface,
            logical,
        })
    }
    pub const fn surface(self) -> SurfaceDescriptor {
        self.surface
    }
    pub const fn logical(self) -> [u32; 2] {
        self.logical
    }
    pub fn region(self) -> (GpuRange, usize) {
        (self.pixels, self.offset)
    }
    pub const fn bytes(self) -> usize {
        self.bytes
    }
    fn overlaps(self, other: Self) -> bool {
        let a = self.address;
        let b = other.address;
        a < b + other.bytes as u64 && b < a + self.bytes as u64
    }
    fn readable(self, epoch: Option<u64>) -> Result<Self, Error> {
        if permits_content(self.surface.content, epoch) {
            Ok(self)
        } else {
            Err(Error::Unsupported)
        }
    }
    fn writable(self, epoch: Option<u64>) -> Result<Self, Error> {
        if !matches!(self.surface.format, Format::Rgba8 | Format::Bgra8) {
            return Err(Error::Unsupported);
        }
        self.readable(epoch)
    }
}

/// CPU-only demand; the device must own these capacities before prepare.
/// There is deliberately no hidden allocation or per-frame arena growth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Demand {
    pub draw_batches: usize,
    pub passes: usize,
    pub instances: usize,
    pub instance_bytes: usize,
    /// Peak live position/varying bytes, reused only after pass retirement.
    pub vertex_bytes: usize,
}
impl Demand {
    fn draw(&mut self, count: usize, pass_instances: usize) -> Result<(), Error> {
        self.instances = self.instances.checked_add(count).ok_or(Error::Capacity)?;
        if self.instances > MAX_INSTANCES {
            return Err(Error::Capacity);
        }
        self.draw_batches += 1;
        // Each batch starts at a fresh 64-byte fetch-aligned address. Account
        // for padding, including alternating one-instance pipeline batches.
        self.instance_bytes = self
            .instance_bytes
            .next_multiple_of(64)
            .checked_add(count.checked_mul(BYTES).ok_or(Error::Capacity)?)
            .ok_or(Error::Capacity)?;
        self.vertex_bytes = self.vertex_bytes.max(pass_instances * 4 * (16 + 128));
        Ok(())
    }
    pub fn fits(self, capacity: Self) -> bool {
        self.draw_batches <= capacity.draw_batches
            && self.passes <= capacity.passes
            && self.instances <= capacity.instances
            && self.instance_bytes <= capacity.instance_bytes
            && self.vertex_bytes <= capacity.vertex_bytes
    }
}

/// Full preflight. A late malformed glyph, feedback alias or capacity failure
/// yields no Plan. It cannot publish an earlier valid prefix of a scene.
pub struct Plan<'a> {
    commands: &'a [Command],
    bindings: &'a [Option<Binding>; TEXTURES],
    font: &'a GlyphMap,
    divisor: u8,
    epoch: u64,
    private_epoch: Option<u64>,
    demand: Demand,
}
impl<'a> Plan<'a> {
    pub fn prepare(
        frame: &'a SceneFrame<'_>,
        bindings: &'a [Option<Binding>; TEXTURES],
        font: &'a GlyphMap,
        current_epoch: u64,
        previous_divisor: u8,
        capacity: Demand,
    ) -> Result<Self, Error> {
        Self::validate(
            frame,
            bindings,
            font,
            current_epoch,
            previous_divisor,
            capacity,
            None,
        )
    }

    fn validate(
        frame: &'a SceneFrame<'_>,
        bindings: &'a [Option<Binding>; TEXTURES],
        font: &'a GlyphMap,
        current_epoch: u64,
        previous_divisor: u8,
        capacity: Demand,
        private_epoch: Option<u64>,
    ) -> Result<Self, Error> {
        if frame.epoch != current_epoch {
            return Err(Error::Invalid);
        }
        let commands = frame.commands()?;
        let divisor = commands
            .iter()
            .find_map(|c| match c {
                Command::Blur { divisor, .. } => Some(*divisor),
                _ => None,
            })
            .unwrap_or(previous_divisor);
        texture_key(ImageId::OUTPUT, divisor)?;
        let mut plan = Self {
            commands,
            bindings,
            font,
            divisor,
            epoch: frame.epoch,
            private_epoch,
            demand: Demand::default(),
        };
        let output = plan.binding(ImageId::OUTPUT)?.writable(private_epoch)?;
        // Blur starts three cleared passes of its own (the UI can refresh its
        // retained wallpaper before Begin OUTPUT). A bare initial Draw cannot
        // inherit undefined output contents.
        if !matches!(
            commands.first(),
            Some(Command::Begin { .. } | Command::Blur { .. })
        ) {
            return Err(Error::Invalid);
        }
        let mut target_id = ImageId::OUTPUT;
        let mut output_seen = false;
        let mut pass_instances = 0;
        for step in plan.steps()? {
            match step {
                Step::Begin { target, .. } => {
                    if !matches!(target.0, 0 | 2 | 3 | 6 | 7 | 9..=14) {
                        return Err(Error::Invalid);
                    }
                    if plan.binding(target)?.writable(private_epoch)?.logical != output.logical {
                        return Err(Error::Invalid);
                    }
                    target_id = target;
                    output_seen |= target == ImageId::OUTPUT;
                    pass_instances = 0;
                    plan.demand.passes += 1;
                }
                Step::Draw(draws) => {
                    let destination = plan.binding(target_id)?.writable(private_epoch)?;
                    let source = plan.binding(draws.source())?.readable(private_epoch)?;
                    let secondary = plan
                        .binding(draws.secondary_source())?
                        .readable(private_epoch)?;
                    // Output rows have physical display order. Sampled
                    // surfaces have the system shader's texture row order.
                    if draws.source() == ImageId::OUTPUT
                        || draws.secondary_source() == ImageId::OUTPUT
                        || destination.overlaps(source)
                        || destination.overlaps(secondary)
                    {
                        return Err(Error::Invalid);
                    }
                    for draw in draws.draws() {
                        Instance::new(draw, font)?;
                        if draw.primitive == Primitive::Glass
                            && (source.logical != output.logical
                                || secondary.logical != output.logical)
                        {
                            return Err(Error::Invalid);
                        }
                        if draw.primitive == Primitive::Layer
                            && (i64::from(draw.source.x) + i64::from(draw.source.w)
                                > i64::from(source.logical[0])
                                || i64::from(draw.source.y) + i64::from(draw.source.h)
                                    > i64::from(source.logical[1]))
                        {
                            return Err(Error::Invalid);
                        }
                        if draw.primitive == Primitive::Glyph {
                            let glyph = font
                                .glyph(draw.parameters[0] as usize)
                                .ok_or(Error::Invalid)?;
                            if glyph.x as u32 + glyph.w as u32 > source.surface.width
                                || glyph.y as u32 + glyph.h as u32 > source.surface.height
                            {
                                return Err(Error::Invalid);
                            }
                        }
                        if draw.primitive == Primitive::Backdrop {
                            let frost = plan.binding(ImageId::FROST)?.readable(private_epoch)?;
                            if destination.overlaps(frost)
                                || source.logical != output.logical
                                || frost.logical != output.logical
                                || [draw.bounds.w as u32, draw.bounds.h as u32] != output.logical
                            {
                                return Err(Error::Invalid);
                            }
                        }
                    }
                    pass_instances += draws.len();
                    plan.demand.draw(draws.len(), pass_instances)?;
                }
                Step::Blur {
                    source,
                    target,
                    divisor: next_divisor,
                    ..
                } => {
                    if next_divisor != divisor
                        || source == ImageId::OUTPUT
                        || !matches!(target, ImageId::FROST | ImageId::MODAL)
                    {
                        return Err(Error::Invalid);
                    }
                    let source = plan.binding(source)?.readable(private_epoch)?;
                    let target_binding = plan.binding(target)?.writable(private_epoch)?;
                    let scratch = plan
                        .binding(ImageId::BLUR_SCRATCH)?
                        .writable(private_epoch)?;
                    if source.overlaps(target_binding)
                        || source.overlaps(scratch)
                        || target_binding.overlaps(scratch)
                        || source.logical != output.logical
                        || source.logical != target_binding.logical
                        || source.logical != scratch.logical
                        || (scratch.surface.width, scratch.surface.height)
                            != (target_binding.surface.width, target_binding.surface.height)
                    {
                        return Err(Error::Invalid);
                    }
                    plan.demand.passes += 3;
                    for _ in 0..3 {
                        plan.demand.draw(1, 1)?;
                    }
                    target_id = target;
                    pass_instances = 1;
                }
            }
        }
        if !output_seen || !plan.demand.fits(capacity) {
            return Err(Error::Capacity);
        }
        Ok(plan)
    }
    pub fn steps(&self) -> Result<Batches<'a>, Error> {
        Batches::new(self.commands, BATCH)
    }
    pub fn binding(&self, id: ImageId) -> Result<Binding, Error> {
        self.bindings[texture_key(id, self.divisor)?].ok_or(Error::Invalid)
    }
    pub(super) fn bindings(&self) -> impl Iterator<Item = Binding> + '_ {
        self.bindings.iter().copied().flatten()
    }
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }
    pub(super) const fn private_epoch(&self) -> Option<u64> {
        self.private_epoch
    }
    pub(super) const fn draw_content(&self) -> Content {
        match self.private_epoch {
            Some(epoch) => Content::Private { epoch },
            None => Content::Public,
        }
    }
    pub const fn divisor(&self) -> u8 {
        self.divisor
    }
    pub const fn demand(&self) -> Demand {
        self.demand
    }
    pub const fn font(&self) -> &GlyphMap {
        self.font
    }

    /// Stage compact OS instances only, into caller-owned CPU memory. A Plan
    /// grants no GPU publication and this memory must not alias live DMA.
    /// Capacity is checked before the first write; a coding failure clears the
    /// entire touched prefix. In particular no earlier draw prefix is usable.
    pub fn write_instances(&self, words: &mut [u32]) -> Result<usize, Error> {
        let required = self.demand.instance_bytes / 4;
        let out = words.get_mut(..required).ok_or(Error::Capacity)?;
        let result = self.encode_instances(out);
        if result.is_err() {
            out.fill(0);
        }
        result
    }
    fn encode_instances(&self, out: &mut [u32]) -> Result<usize, Error> {
        let mut at: usize = 0;
        let mut begin_batch = |out: &mut [u32], count: usize| -> Result<usize, Error> {
            let start = at.next_multiple_of(16); // 64-byte native fetch alignment
            let end = start
                .checked_add(count.checked_mul(BYTES / 4).ok_or(Error::Capacity)?)
                .ok_or(Error::Capacity)?;
            out.get_mut(at..start).ok_or(Error::Capacity)?.fill(0);
            if end > out.len() {
                return Err(Error::Capacity);
            }
            at = end;
            Ok(start)
        };
        for step in self.steps()? {
            match step {
                Step::Draw(draws) => {
                    let first = begin_batch(out, draws.len())?;
                    for (i, draw) in draws.draws().enumerate() {
                        let start = first + i * BYTES / 4;
                        out[start..start + BYTES / 4]
                            .copy_from_slice(Instance::new(draw, self.font)?.words());
                    }
                }
                Step::Blur { source, .. } => {
                    let logical = self.binding(source)?.logical;
                    let bounds = Rect::new(0, 0, logical[0] as i32, logical[1] as i32);
                    let instance = Instance::new(
                        Draw {
                            primitive: Primitive::Image,
                            bounds,
                            clip: bounds,
                            source: bounds,
                            alpha: 255,
                            ..Draw::default()
                        },
                        self.font,
                    )?;
                    for _ in 0..3 {
                        let start = begin_batch(out, 1)?;
                        out[start..start + BYTES / 4].copy_from_slice(instance.words());
                    }
                }
                Step::Begin { .. } => {}
            }
        }
        if at != out.len() {
            return Err(Error::Invalid);
        }
        Ok(at)
    }
}
