//! Control/bulk ownership and bounded HID event collection.
use super::*;
impl Controller {
    pub(super) fn transfer_event(&mut self, e: Trb) -> Result<(), &'static str> {
        let slot = usize::from(e.slot());
        let endpoint = e.endpoint();
        if slot == 0 || slot > SLOTS || self.slots[slot].id == 0 {
            self.fail();
            return Err("xHCI invalid transfer slot");
        }
        let s = &mut self.slots[slot];
        if endpoint == 1 {
            if s.control_data != 0
                && e.parameter as usize == s.control_data
                && s.control_data_event.is_none()
            {
                if !wire::exact_completion(e, s.control_length) {
                    self.fail();
                    return Err("USB control data phase short/failed; DMA quarantined");
                }
                s.control_data_event = Some(e);
                return Ok(());
            }
            if s.control_pending == 0
                || e.parameter as usize != s.control_pending
                || s.control_event.is_some()
            {
                self.fail();
                return Err("xHCI unmatched control completion");
            }
            s.control_event = Some(e);
            return Ok(());
        }
        let Some(i) = s.pipes[..s.pipe_count]
            .iter()
            .position(|p| p.descriptor.dci() == endpoint)
        else {
            self.fail();
            return Err("xHCI unexpected endpoint");
        };
        let p = &mut s.pipes[i];
        if p.pending == 0
            || e.parameter as usize != p.pending
            || p.completion.is_some()
            || e.residual() > p.requested
        {
            self.fail();
            return Err("xHCI unmatched transfer completion");
        }
        if p.class == Class::Storage {
            p.completion = Some(e)
        } else {
            let n = p.requested - e.residual();
            p.pending = 0;
            if !matches!(e.completion(), 1 | 13) {
                self.fail();
                return Err("USB input transfer failed");
            }
            let mut report = [0u8; 8];
            if n > 8 {
                self.fail();
                return Err("USB HID report overflow");
            }
            dma::copy_out(p.data, &mut report[..n])?;
            let class = p.class;
            if class == Class::Keyboard {
                if let Ok((keys, modifiers)) = p.keyboard.report(&report[..n]) {
                    for usage in keys {
                        if let Some(code) = protocol::physical_key(usage) {
                            self.push_input(InputEvent::KeyPress(KeyCode::Physical {
                                code,
                                modifiers,
                            }))
                        }
                    }
                }
            } else if class == Class::Mouse {
                if n < 3 {
                    self.cancel_pointer()
                } else {
                    self.pointer(&report[..n])
                }
            } else if class == Class::Hub
                && report[..n].iter().any(|&x| x != 0)
                && !self.enumerating
            {
                // A topology change requires class control/status work outside
                // the input/render path. Conservatively retire this epoch.
                self.fail();
                return Err("USB hub topology changed; epoch retired");
            }
            if self.online {
                self.arm_input(slot, i)?
            }
        }
        Ok(())
    }
    fn push_input(&mut self, event: InputEvent) {
        if self.input_len == INPUT_CAPACITY {
            // Lost pointer transitions must never synthesize a release/click.
            self.input.fill(None);
            self.input_len = 0;
            self.input_read = 0;
            self.pointer_down = false;
            self.input[0] = Some(InputSample::observed(
                InputEvent::Touch {
                    x: self.pointer_x as u32,
                    y: self.pointer_y as u32,
                    phase: TouchPhase::Cancel,
                },
                crate::timer::microseconds(),
            ));
            self.input_len = 1;
            return;
        }
        self.input[(self.input_read + self.input_len) % INPUT_CAPACITY] =
            Some(InputSample::observed(event, crate::timer::microseconds()));
        self.input_len += 1;
    }
    pub fn take_input(&mut self) -> Option<InputSample> {
        if self.online {
            let _ = self.harvest();
        }
        if self.input_len == 0 {
            return None;
        }
        let item = self.input[self.input_read].take();
        self.input_read = (self.input_read + 1) % INPUT_CAPACITY;
        self.input_len -= 1;
        item
    }
    pub(super) fn cancel_pointer(&mut self) {
        if self.pointer_down {
            self.pointer_down = false;
            self.push_input(InputEvent::Touch {
                x: self.pointer_x as u32,
                y: self.pointer_y as u32,
                phase: TouchPhase::Cancel,
            })
        }
    }
    fn pointer(&mut self, report: &[u8]) {
        if report[0] & !7 != 0 {
            self.cancel_pointer();
            return;
        }
        self.pointer_x = (self.pointer_x + i32::from(report[1] as i8)).clamp(0, self.width - 1);
        self.pointer_y = (self.pointer_y + i32::from(report[2] as i8)).clamp(0, self.height - 1);
        let down = report[0] & 1 != 0;
        if down || self.pointer_down {
            let phase = if down && !self.pointer_down {
                TouchPhase::Down
            } else if !down {
                TouchPhase::Up
            } else {
                TouchPhase::Move
            };
            self.pointer_down = down;
            self.push_input(InputEvent::Touch {
                x: self.pointer_x as u32,
                y: self.pointer_y as u32,
                phase,
            });
        }
    }
    pub(super) fn arm_input(&mut self, slot: usize, index: usize) -> Result<(), &'static str> {
        let p = &mut self.slots[slot].pipes[index];
        if p.pending != 0 {
            return Err("USB input TD already active");
        }
        p.requested = if p.class == Class::Keyboard {
            8
        } else {
            usize::from(p.descriptor.packet).min(8)
        };
        p.pending = p.ring.push(Trb::new(
            p.data as u64,
            p.requested as u32,
            (1 << 10) | (1 << 5) | (1 << 2),
        ));
        unsafe { write32(self.doorbells + slot * 4, u32::from(p.descriptor.dci())) };
        Ok(())
    }
    pub fn control(
        &mut self,
        slot: usize,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        bytes: &mut [u8],
    ) -> Result<usize, &'static str> {
        if !self.online || slot == 0 || slot > SLOTS || bytes.len() > 4096 {
            return Err("USB control bounds/offline");
        }
        let s = &mut self.slots[slot];
        if s.id == 0 || s.control_pending != 0 {
            return Err("USB control ownership");
        }
        let length = bytes.len();
        let input = request_type & 128 != 0;
        if input {
            dma::clear(s.data, length)
        } else {
            dma::copy_in(s.data, bytes)?
        }
        s.control_event = None;
        s.control_data_event = None;
        s.control_data = 0;
        s.control_length = length;
        s.control.push(wire::setup(
            request_type,
            request,
            value,
            index,
            length as u16,
        ));
        if length != 0 {
            s.control_data = s.control.push(Trb::new(
                s.data as u64,
                length as u32,
                (3 << 10) | (1 << 5) | (1 << 2) | if input { 1 << 16 } else { 0 },
            ));
        }
        s.control_pending = s.control.push(Trb::new(
            0,
            0,
            (4 << 10) | (1 << 5) | if !input || length == 0 { 1 << 16 } else { 0 },
        ));
        unsafe { write32(self.doorbells + slot * 4, 1) };
        let start = crate::timer::microseconds();
        loop {
            self.harvest()?;
            if let Some(e) = self.slots[slot].control_event.take() {
                let s = &mut self.slots[slot];
                s.control_pending = 0;
                if !wire::exact_completion(e, 0) || length != 0 && s.control_data_event.is_none() {
                    self.fail();
                    return Err("USB control completion rejected");
                }
                if input {
                    dma::copy_out(s.data, bytes)?
                }
                dma::clear(s.data, length);
                s.control_data = 0;
                s.control_data_event = None;
                return Ok(length);
            }
            if crate::timer::microseconds().saturating_sub(start) >= TRANSFER_TIMEOUT {
                self.fail();
                return Err("USB control timeout; DMA quarantined");
            }
            core::hint::spin_loop();
        }
    }
    pub fn bulk(
        &mut self,
        slot: usize,
        index: usize,
        bytes: &mut [u8],
        input: bool,
    ) -> Result<usize, &'static str> {
        if !self.online
            || slot == 0
            || slot > SLOTS
            || index >= self.slots[slot].pipe_count
            || bytes.len() > protocol::TRANSFER_BYTES
        {
            return Err("USB bulk bounds");
        }
        let p = &mut self.slots[slot].pipes[index];
        if p.class != Class::Storage || p.pending != 0 || p.descriptor.input() != input {
            return Err("USB bulk owner/direction");
        }
        p.completion = None;
        p.requested = bytes.len();
        if input {
            dma::clear(p.data, bytes.len())
        } else {
            dma::copy_in(p.data, bytes)?
        }
        p.pending = p.ring.push(Trb::new(
            p.data as u64,
            bytes.len() as u32,
            (1 << 10) | (1 << 5) | (1 << 2),
        ));
        unsafe { write32(self.doorbells + slot * 4, u32::from(p.descriptor.dci())) };
        let start = crate::timer::microseconds();
        loop {
            self.harvest()?;
            if let Some(e) = self.slots[slot].pipes[index].completion.take() {
                let p = &mut self.slots[slot].pipes[index];
                p.pending = 0;
                if !matches!(e.completion(), 1 | 13) || e.residual() > bytes.len() {
                    return Err("USB bulk transport failed");
                }
                let actual = bytes.len() - e.residual();
                if input {
                    dma::copy_out(p.data, &mut bytes[..actual])?
                }
                dma::clear(p.data, bytes.len());
                return Ok(actual);
            }
            if crate::timer::microseconds().saturating_sub(start) >= TRANSFER_TIMEOUT {
                self.fail();
                return Err("USB bulk timeout; DMA quarantined");
            }
            core::hint::spin_loop();
        }
    }
}
