//! Public, storage-free diagnostic only. Observe the final pass after its
//! exact output acceptance; no arbitrary pointer or production readback API.
use super::super::layout::{Mapping, Use};
use super::{Device, Hardware};
use gen_graphics::{FrameToken, GraphicsError as Error};

#[path = "public_mesh.rs"]
mod mesh;

fn words(hw: &mut impl Hardware, map: Mapping, address: u64, out: &mut [u32]) -> Result<(), Error> {
    if out.len() > 4 || !address.is_multiple_of(4) {
        return Err(Error::Invalid);
    }
    let start = address
        .checked_sub(map.virtual_start)
        .ok_or(Error::Invalid)?;
    let end = start
        .checked_add((out.len() * 4) as u64)
        .ok_or(Error::Capacity)?;
    if end > map.physical.size {
        return Err(Error::Invalid);
    }
    let mut offsets = [0; 4];
    for (i, offset) in offsets[..out.len()].iter_mut().enumerate() {
        *offset = start as usize + i * 4;
    }
    hw.sample_public(map, &offsets[..out.len()], out)
}

fn pointer(hw: &mut impl Hardware, map: Mapping, address: u64) -> Result<u64, Error> {
    let mut pair = [0; 2];
    words(hw, map, address, &mut pair)?;
    Ok(u64::from(pair[0]) | u64::from(pair[1]) << 32)
}

impl<H: Hardware> Device<H> {
    /// Future public jobs only. The exact retired-frame read also requires
    /// the BSP's storage-free preview scope; an in-flight or production frame
    /// cannot change scheduling. The setting resets on erasure/revocation.
    pub fn set_public_chain(
        &mut self,
        chain: super::super::packets::PublicChain,
    ) -> Result<(), Error> {
        let token = self.observed.ok_or(Error::Invalid)?.token;
        let (commands, vertex) = self.public_vertex(token, 0)?;
        words(&mut self.hw, commands, vertex, &mut [0])?;
        self.public_chain = chain;
        Ok(())
    }

    /// Replace only future public fragment states with the pinned magenta
    /// shader. Geometry, batch links and varying storage remain unchanged.
    /// A successful read on the exact accepted frame proves the BSP's public,
    /// storage-free boot scope; production transports reject that read.
    pub fn set_public_flat_fragment(&mut self, enabled: bool) -> Result<(), Error> {
        let token = self.observed.ok_or(Error::Invalid)?.token;
        let (commands, vertex) = self.public_vertex(token, 0)?;
        words(&mut self.hw, commands, vertex, &mut [0])?;
        self.public_flat_fragment = enabled;
        Ok(())
    }

    fn public_vertex(&mut self, token: FrameToken, batch: usize) -> Result<(Mapping, u64), Error> {
        let lease = self.observed.ok_or(Error::Invalid)?;
        if !self.available() || lease.token != token || token.epoch != self.stream.epoch() {
            return Err(Error::Invalid);
        }
        let pass = *self.passes[..self.count].last().ok_or(Error::Invalid)?;
        if batch >= usize::from(pass.draw_batches()) {
            return Err(Error::Invalid);
        }
        let commands = self.layout.mapping(Use::Commands).ok_or(Error::Invalid)?;
        let mut vertex = u64::from(pass.geometry_head().ok_or(Error::Invalid)?);
        for _ in 0..batch {
            let tiler = pointer(&mut self.hw, commands, vertex + 24)?;
            vertex = pointer(&mut self.hw, commands, tiler + 24)?;
        }
        Ok((commands, vertex))
    }

    /// Final-pass job status, first/last transformed vertex, first local
    /// varying and first input XY. All are from public fixtures. Earlier
    /// passes reuse the varying arena and cannot be inspected after retirement.
    pub fn sample_public_geometry(
        &mut self,
        token: FrameToken,
        batch: usize,
    ) -> Result<[u32; 16], Error> {
        let (commands, vertex) = self.public_vertex(token, batch)?;
        let varyings = self.layout.mapping(Use::Varyings).ok_or(Error::Invalid)?;
        let inputs = self.layout.mapping(Use::Inputs).ok_or(Error::Invalid)?;
        let tiler = pointer(&mut self.hw, commands, vertex + 24)?;
        let mut out = [0; 16];
        words(&mut self.hw, commands, vertex, &mut out[..1])?;
        words(&mut self.hw, commands, tiler, &mut out[1..2])?;
        let count = (pointer(&mut self.hw, commands, vertex + 32)? & 0xffff_ffff) + 1;
        if count == 0 || count > (gen_graphics::MAX_COMMANDS * 4) as u64 {
            return Err(Error::Invalid);
        }
        let position = pointer(&mut self.hw, commands, tiler + 144)?;
        words(&mut self.hw, varyings, position, &mut out[2..6])?;
        words(
            &mut self.hw,
            varyings,
            position + (count - 1) * 16,
            &mut out[6..10],
        )?;
        let buffers = pointer(&mut self.hw, commands, vertex + 144)?;
        let varying = pointer(&mut self.hw, commands, buffers)? & 0x00ff_ffff_ffff_ffc0;
        words(&mut self.hw, varyings, varying, &mut out[10..14])?;
        let attributes = pointer(&mut self.hw, commands, vertex + 128)?;
        let instance = pointer(&mut self.hw, commands, attributes + 16)? & 0x00ff_ffff_ffff_ffc0;
        words(&mut self.hw, inputs, instance, &mut out[14..])?;
        Ok(out)
    }

    /// Eight float4 fragment inputs for the first vertex of one public batch.
    /// This is diagnostic storage only, under the same retired-frame lease.
    pub fn sample_public_varyings(
        &mut self,
        token: FrameToken,
        batch: usize,
    ) -> Result<[u32; 32], Error> {
        let (commands, vertex) = self.public_vertex(token, batch)?;
        let varyings = self.layout.mapping(Use::Varyings).ok_or(Error::Invalid)?;
        let buffers = pointer(&mut self.hw, commands, vertex + 144)?;
        let varying = pointer(&mut self.hw, commands, buffers)? & 0x00ff_ffff_ffff_ffc0;
        let mut out = [0; 32];
        for (i, group) in out.chunks_exact_mut(4).enumerate() {
            words(&mut self.hw, varyings, varying + (i * 16) as u64, group)?;
        }
        Ok(out)
    }
}
