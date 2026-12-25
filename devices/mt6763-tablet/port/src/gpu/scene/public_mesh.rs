//! Complete geometry audit of the public mixed-batch fixture. Never linked
//! into production. Reads only a retired final pass, with fixed work limits.
use super::{Device, Error, FrameToken, Hardware, Mapping, Use, pointer, words};
use gen_hal::viewport::Viewport;

const MAX_BATCHES: usize = 256;
const MAX_VERTICES: u32 = 1536;
const INSTANCE_BYTES: u64 = gen_graphics::instance::BYTES as u64;

#[derive(Debug, Default)]
pub struct PublicMesh {
    pub batches: u32,
    pub vertices: u32,
    pub bad_jobs: u32,
    pub bad_positions: u32,
    pub first_bad: u32,
    pub actual: [u32; 4],
    pub expected: [u32; 4],
    pub bounds: [u32; 4],
    pub maximum_error: f32,
    pub nonfinite: u32,
    /// Tiler context (24 u64), followed by its heap descriptor (4 u64).
    pub workspace: [u64; 28],
}

fn span(map: Mapping, address: u64, bytes: u64, alignment: u64) -> Result<(), Error> {
    let end = address.checked_add(bytes).ok_or(Error::Invalid)?;
    if !address.is_multiple_of(alignment)
        || address < map.virtual_start
        || end.checked_sub(map.virtual_start).ok_or(Error::Invalid)? > map.physical.size
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl PublicMesh {
    fn observe(&mut self, actual: [u32; 4], expected: [f32; 4], bounds: [u32; 4]) {
        let floats = actual.map(f32::from_bits);
        let finite = floats.iter().all(|v| v.is_finite());
        let mut wrong = !finite;
        for (component, (a, e)) in floats.into_iter().zip(expected).enumerate() {
            if a.is_finite() {
                let error = (a - e).abs();
                self.maximum_error = self.maximum_error.max(error);
                // Bifrost SNAP4 rounds screen XY to 1/256 pixel. Z/W are exact.
                wrong |= error > if component < 2 { 1.0 / 256.0 } else { 0.0 };
            }
        }
        self.nonfinite += u32::from(!finite);
        if wrong {
            if self.bad_positions == 0 {
                self.first_bad = self.vertices;
                self.actual = actual;
                self.expected = expected.map(f32::to_bits);
                self.bounds = bounds;
            }
            self.bad_positions += 1;
        }
        self.vertices += 1;
    }
}

impl<H: Hardware> Device<H> {
    pub fn audit_public_mesh(&mut self, token: FrameToken) -> Result<PublicMesh, Error> {
        let (commands, mut vertex) = self.public_vertex(token, 0)?;
        let pass = *self.passes[..self.count].last().ok_or(Error::Invalid)?;
        let batches = usize::from(pass.draw_batches());
        if batches == 0 || batches > MAX_BATCHES {
            return Err(Error::Capacity);
        }
        let lease = self.observed.ok_or(Error::Invalid)?;
        let binding = self.layout.bindings(lease.output)?[0].ok_or(Error::Invalid)?;
        let [lw, lh] = binding.logical();
        let surface = binding.surface();
        let viewport = Viewport::fit(
            surface.width as usize,
            surface.height as usize,
            lw as usize,
            lh as usize,
        )
        .ok_or(Error::Invalid)?;
        let scale = [
            viewport.width as f32 / lw as f32,
            viewport.height as f32 / lh as f32,
        ];
        let varyings = self.layout.mapping(Use::Varyings).ok_or(Error::Invalid)?;
        let inputs = self.layout.mapping(Use::Inputs).ok_or(Error::Invalid)?;
        let mut audit = PublicMesh {
            first_bad: u32::MAX,
            ..PublicMesh::default()
        };
        let mut context = 0;
        for _ in 0..batches {
            span(commands, vertex, 192, 64)?;
            let tiler = pointer(&mut self.hw, commands, vertex + 24)?;
            span(commands, tiler, 256, 64)?;
            let mut status = [0];
            words(&mut self.hw, commands, vertex, &mut status)?;
            audit.bad_jobs += u32::from(status[0] != 1);
            words(&mut self.hw, commands, tiler, &mut status)?;
            audit.bad_jobs += u32::from(status[0] != 1);
            let count = (pointer(&mut self.hw, commands, vertex + 32)? & 0xffff_ffff) + 1;
            if !count.is_multiple_of(4) || count > u64::from(MAX_VERTICES - audit.vertices) {
                return Err(Error::Capacity);
            }
            let positions = pointer(&mut self.hw, commands, tiler + 144)?;
            span(varyings, positions, count * 16, 64)?;
            let attributes = pointer(&mut self.hw, commands, vertex + 128)?;
            span(commands, attributes, 32, 16)?;
            let instances =
                pointer(&mut self.hw, commands, attributes + 16)? & 0x00ff_ffff_ffff_ffc0;
            span(inputs, instances, count / 4 * INSTANCE_BYTES, 64)?;
            let next_context = pointer(&mut self.hw, commands, tiler + 72)?;
            if context != 0 && next_context != context {
                return Err(Error::Invalid);
            }
            context = next_context;
            for instance in 0..count / 4 {
                let mut bounds = [0; 4];
                words(
                    &mut self.hw,
                    inputs,
                    instances + instance * INSTANCE_BYTES,
                    &mut bounds,
                )?;
                let [x, y, w, h] = bounds.map(|v| v as i32 as f32);
                for corner in 0..4 {
                    let mut actual = [0; 4];
                    words(
                        &mut self.hw,
                        varyings,
                        positions + (instance * 4 + corner) * 16,
                        &mut actual,
                    )?;
                    audit.observe(
                        actual,
                        [
                            viewport.left as f32 + (x + (corner & 1) as f32 * w) * scale[0],
                            viewport.top as f32 + (y + (corner >> 1) as f32 * h) * scale[1],
                            0.5,
                            1.0,
                        ],
                        bounds,
                    );
                }
            }
            audit.batches += 1;
            let next = pointer(&mut self.hw, commands, tiler + 24)?;
            if (audit.batches as usize == batches && next != 0)
                || (audit.batches as usize != batches && next <= tiler)
            {
                return Err(Error::Invalid);
            }
            vertex = next;
        }
        span(commands, context, 192, 64)?;
        let heap = pointer(&mut self.hw, commands, context + 24)?;
        span(commands, heap, 32, 64)?;
        for (n, word) in audit.workspace.iter_mut().enumerate() {
            let address = if n < 24 {
                context + n as u64 * 8
            } else {
                heap + (n - 24) as u64 * 8
            };
            *word = pointer(&mut self.hw, commands, address)?;
        }
        Ok(audit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_counts_every_corner_and_keeps_the_first_failure() {
        let mut audit = PublicMesh {
            first_bad: u32::MAX,
            ..PublicMesh::default()
        };
        let bounds = [20, 40, 50, 38];
        let expected = [48.0, 64.0, 0.5, 1.0];
        audit.observe(expected.map(f32::to_bits), expected, bounds);
        let mut middle = expected;
        middle[0] += 3.0;
        audit.observe(middle.map(f32::to_bits), expected, bounds);
        audit.observe([0x7fc00001, 0, 0, 0], expected, bounds);
        audit.observe(expected.map(f32::to_bits), expected, bounds);
        assert_eq!(
            (audit.vertices, audit.bad_positions, audit.first_bad),
            (4, 2, 1)
        );
        assert_eq!(audit.actual, middle.map(f32::to_bits));
        assert_eq!(audit.nonfinite, 1);
        assert_eq!(audit.bounds, bounds);
    }

    #[test]
    fn mesh_tolerates_only_the_documented_screen_snap_error() {
        let mut audit = PublicMesh::default();
        for delta in [-1.0 / 256.0, 0.0, 1.0 / 256.0] {
            audit.observe(
                [137.6 + delta, -10.0, 0.5, 1.0].map(f32::to_bits),
                [137.6, -10.0, 0.5, 1.0],
                [0; 4],
            );
        }
        assert_eq!(audit.bad_positions, 0);
        audit.observe(
            [137.61, -10.0, 0.5, 1.0].map(f32::to_bits),
            [137.6, -10.0, 0.5, 1.0],
            [0; 4],
        );
        assert_eq!(audit.bad_positions, 1);
    }
}
