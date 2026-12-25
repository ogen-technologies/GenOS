//! Bounded asynchronous VirtIO 2D presenter after a verified VirGL reset.
//! CPU rasterization uses the BSP's existing DMA framebuffer; no extra image.
use super::virtio_gpu::{Configuration, Ticket, Transport};
use crate::arch::aarch64::timer;
use gen_graphics::{GraphicsError as Error, virtio::Request};
use gen_hal::PixelRect;

pub struct CpuPresenter {
    transport: Transport,
    tickets: [Option<Ticket>; 3],
    since: u64,
    width: u32,
    height: u32,
    failed: bool,
}
impl CpuPresenter {
    /// # Safety
    /// All old GPU DMA is stopped; caller exclusively owns configured DMA and
    /// the disjoint mapped framebuffer. The CPU must not write while !ready().
    pub unsafe fn init(
        config: Configuration,
        framebuffer: usize,
        width: usize,
        height: usize,
    ) -> Result<Self, Error> {
        let bytes = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .filter(|n| *n <= u32::MAX as usize)
            .ok_or(Error::Capacity)?;
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || !framebuffer.is_multiple_of(4096)
        {
            return Err(Error::Invalid);
        }
        let mut transport = unsafe { Transport::init_2d(config)? };
        // Only a public black image is attached during recovery.
        unsafe {
            core::ptr::write_bytes(framebuffer as *mut u8, 0, bytes);
        }
        let create = [1, 2, width as u32, height as u32]; // B8G8R8X8_UNORM
        let backing = [
            1,
            1,
            framebuffer as u32,
            ((framebuffer as u64) >> 32) as u32,
            bytes as u32,
            0,
        ];
        let requests = [
            Request {
                kind: 0x101,
                payload: &create,
                ..Request::EMPTY
            },
            Request {
                kind: 0x106,
                payload: &backing,
                ..Request::EMPTY
            },
        ];
        let mut tickets = [None; 3];
        if let Err(error) = transport.submit_batch(&requests, &mut tickets[..2]) {
            let _ = transport.stop();
            return Err(error);
        }
        Ok(Self {
            transport,
            tickets,
            since: timer::ticks(),
            width: width as u32,
            height: height as u32,
            failed: false,
        })
    }
    pub fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), Error> {
        let result = self.transport.enable_interrupts::<C>();
        self.checked(result)
    }
    pub fn poll(&mut self) -> Result<(), Error> {
        let result = self.poll_inner();
        self.checked(result)
    }
    fn checked(&mut self, result: Result<(), Error>) -> Result<(), Error> {
        if result.is_err() && !self.failed {
            self.failed = true;
            // Memory stays quarantined even if the reset cannot be verified.
            let _ = self.transport.stop();
        }
        result
    }
    fn poll_inner(&mut self) -> Result<(), Error> {
        if self.failed {
            return Err(Error::DeviceLost);
        }
        self.transport.poll()?;
        if self
            .tickets
            .iter()
            .flatten()
            .all(|t| self.transport.done(*t))
        {
            for ticket in &mut self.tickets {
                if let Some(t) = ticket.take() {
                    self.transport.release(t)?;
                }
            }
        } else if timer::ticks().saturating_sub(self.since) > timer::frequency() / 2 {
            return Err(Error::Timeout);
        }
        Ok(())
    }
    pub fn ready(&self) -> bool {
        !self.failed && self.tickets.iter().all(Option::is_none)
    }
    pub fn present(&mut self, area: Option<PixelRect>) -> Result<(), Error> {
        if !self.ready() {
            return Err(Error::Busy);
        }
        let r = area.unwrap_or(PixelRect {
            x: 0,
            y: 0,
            width: self.width as usize,
            height: self.height as usize,
        });
        if r.width == 0
            || r.height == 0
            || r.x
                .checked_add(r.width)
                .is_none_or(|n| n > self.width as usize)
            || r.y
                .checked_add(r.height)
                .is_none_or(|n| n > self.height as usize)
        {
            return Err(Error::Invalid);
        }
        let offset = (r.y * self.width as usize + r.x) * 4;
        let transfer = [
            r.x as u32,
            r.y as u32,
            r.width as u32,
            r.height as u32,
            offset as u32,
            0,
            1,
            0,
        ];
        let scanout = [0, 0, self.width, self.height, 0, 1];
        let flush = [
            r.x as u32,
            r.y as u32,
            r.width as u32,
            r.height as u32,
            1,
            0,
        ];
        let requests = [
            Request {
                kind: 0x105,
                payload: &transfer,
                ..Request::EMPTY
            },
            Request {
                kind: 0x103,
                payload: &scanout,
                ..Request::EMPTY
            },
            Request {
                kind: 0x104,
                payload: &flush,
                fenced: true,
                ..Request::EMPTY
            },
        ];
        let result = self.transport.submit_batch(&requests, &mut self.tickets);
        self.checked(result)?;
        self.since = timer::ticks();
        Ok(())
    }
}
