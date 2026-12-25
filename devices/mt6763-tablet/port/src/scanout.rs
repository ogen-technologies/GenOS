//! Checked addressing of an inherited scanout. This does not initialize DSI,
//! enable a panel, switch overlay layers or establish vertical synchronization.
use crate::{Error, handoff::Framebuffer};

pub mod frame_irq;
pub mod observation;
pub mod path;
pub mod stream;
pub mod update;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scanout {
    width: usize,
    height: usize,
    stride_pixels: usize,
    frame_pixels: usize,
    buffers: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub pixel_offset: usize,
    pub pixel_count: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub enabled: bool,
    pub address: usize,
    pub width: usize,
    pub height: usize,
    pub pitch_bytes: usize,
}

impl Scanout {
    /// Read-only selection. Unknown/translated addresses or cropped layers
    /// require the conservative all-buffer path; never derive a write pointer
    /// from a peripheral register.
    pub fn active_buffers(self, base: usize, layers: &[Layer]) -> Option<u8> {
        if layers.len() != 4 {
            return None;
        }
        let mut mask = 0;
        for layer in layers.iter().filter(|l| l.enabled) {
            if layer.width != self.width
                || layer.height != self.height
                || layer.pitch_bytes != self.stride_pixels * 4
            {
                return None;
            }
            let offset = layer.address.checked_sub(base)?;
            let bytes = self.frame_pixels * 4;
            if !offset.is_multiple_of(bytes) || offset / bytes >= self.buffers {
                return None;
            }
            mask |= 1 << (offset / bytes);
        }
        (mask != 0).then_some(mask)
    }
    pub fn from_handoff(framebuffer: Framebuffer) -> Result<Self, Error> {
        if framebuffer.width == 0
            || framebuffer.height == 0
            || framebuffer.stride < framebuffer.width
            || !(1..=3).contains(&framebuffer.buffers)
            || !framebuffer.address.is_multiple_of(4096)
        {
            return Err(Error::Bounds);
        }
        let frame_pixels = framebuffer
            .stride
            .checked_mul(framebuffer.height)
            .ok_or(Error::Bounds)?;
        let bytes = frame_pixels
            .checked_mul(framebuffer.buffers)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(Error::Bounds)?;
        if bytes > framebuffer.reserved_bytes
            || framebuffer
                .address
                .checked_add(framebuffer.reserved_bytes)
                .is_none()
        {
            return Err(Error::Bounds);
        }
        Ok(Self {
            width: framebuffer.width,
            height: framebuffer.height,
            stride_pixels: framebuffer.stride,
            frame_pixels,
            buffers: framebuffer.buffers,
        })
    }

    /// A clipped active-pixel row. Padding, other buffers and the DAL tail can
    /// never be exposed. Values are pixel indices, not physical addresses.
    pub fn row(self, buffer: usize, y: usize, x: usize, width: usize) -> Option<Row> {
        if buffer >= self.buffers || y >= self.height || x >= self.width || width == 0 {
            return None;
        }
        Some(Row {
            pixel_offset: buffer * self.frame_pixels + y * self.stride_pixels + x,
            pixel_count: width.min(self.width - x),
        })
    }
}
