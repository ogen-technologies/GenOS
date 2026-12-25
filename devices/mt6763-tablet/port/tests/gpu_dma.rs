use gen_boot::Region;
use ogen_t40_port::gpu::{
    arena::{Error as RamError, Memory},
    dma,
    dma_image::{self, Arena, Image},
    fault,
    fault_case::Case,
    memory::{Error, Register, Registers},
    power::Counter,
    shader, shader_code,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
type Words = Rc<RefCell<Vec<u64>>>;
#[path = "support/display_model.rs"]
mod display_model;
#[path = "support/raster_model.rs"]
mod raster_model;
#[path = "support/scanout_model.rs"]
mod scanout_model;
#[path = "support/vertex_model.rs"]
mod vertex_model;
struct Ram(Words);
impl Memory for Ram {
    fn base(&self) -> u64 {
        dma_image::BASE
    }
    fn words(&self) -> usize {
        self.0.borrow().len()
    }
    fn read(&mut self, i: usize) -> Result<u64, RamError> {
        Ok(self.0.borrow()[i])
    }
    fn write(&mut self, i: usize, v: u64) -> Result<(), RamError> {
        self.0.borrow_mut()[i] = v;
        Ok(())
    }
    fn publish(&mut self) {}
}
fn claim() -> Arena {
    Arena::claim(Region::new(0x40080000, 0xc800000).unwrap(), []).unwrap()
}
struct Clock {
    ticks: u64,
    frozen: bool,
}
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        if !self.frozen {
            self.ticks = self.ticks.wrapping_add(1000);
        }
        self.ticks
    }
}
fn translate(words: &[u64], va: u64, write: bool) -> Option<usize> {
    if va >> 48 != 0 {
        return None;
    }
    let mut table = dma_image::ROOT;
    for level in 0..4 {
        let offset = usize::try_from(table.checked_sub(dma_image::BASE)?).ok()? / 8;
        let index = ((va >> (39 - level * 9)) & 511) as usize;
        let entry = *words.get(offset + index)?;
        if level == 3 {
            if entry & 3 != 1
                || entry & 64 == 0
                || (write && entry & 128 == 0)
                || entry & (1 << 54) == 0
            {
                return None;
            }
            let pa = (entry & 0x000000fffffff000) | (va & 4095);
            return usize::try_from(pa.checked_sub(dma_image::BASE)?)
                .ok()
                .filter(|&v| v < dma_image::BYTES)
                .map(|v| v / 8);
        }
        if entry & 3 != 3 {
            return None;
        }
        table = entry & 0x000000fffffff000;
    }
    None
}
struct Bus {
    regs: BTreeMap<u16, u32>,
    ram: Words,
    writes: Vec<(u16, u32)>,
    reads: usize,
    fail: usize,
    after: bool,
    stalled: bool,
    no_flush: bool,
    stale: bool,
    corrupt: bool,
    wrong_value: bool,
    fault: bool,
    stuck_as: bool,
    priority_raz: bool,
    config_read_xor: u32,
    job_status: u32,
    stale_header: bool,
    no_done: bool,
    clear_fault: bool,
    clear_wrong_pixel: bool,
    clear_corrupt_padding: bool,
    clear_corrupt_row_padding: bool,
    clear_skip_last_tile: bool,
    negative: bool,
    negative_defect: u8,
    negative_events: Rc<Cell<u32>>,
    stopped: bool,
    terminal_status: u32,
    clear_terminal_on_ack: bool,
    sample_state_on_ack: bool,
    post_ack_change: Option<(u16, u32)>,
    post_retirement_change: Option<(u16, u32)>,
    fault_header_writeback: bool,
    shader_code: Option<Words>,
    shader_skip: bool,
    shader_code_corrupt: bool,
    sampled_defect: u8,
    vertex_scope: bool,
    vertex_defect: u8,
    raster_scope: bool,
    raster_defect: u8,
    scanout_tables: Option<Words>,
    scanout_pixels: Option<Words>,
    scanout_defect: u8,
    scanout_jobs: usize,
}
impl Bus {
    fn new(ram: Words) -> Self {
        Self {
            regs: [
                (0, 0x60a00002),
                (0x14, 0x2830),
                (0x18, 0xff),
                (0x1c, 7),
                (0xc0, 0x20e),
                (0xc4, 0x4fe),
                (0x100, 3),
                (0x110, 1),
                (0x120, 1),
            ]
            .into(),
            ram,
            writes: vec![],
            reads: 0,
            fail: 0,
            after: false,
            stalled: false,
            no_flush: false,
            stale: false,
            corrupt: false,
            wrong_value: false,
            fault: false,
            stuck_as: false,
            priority_raz: true,
            config_read_xor: 0,
            job_status: 0,
            stale_header: false,
            no_done: false,
            clear_fault: false,
            clear_wrong_pixel: false,
            clear_corrupt_padding: false,
            clear_corrupt_row_padding: false,
            clear_skip_last_tile: false,
            negative: false,
            negative_defect: 0,
            negative_events: Rc::new(Cell::new(0)),
            stopped: false,
            terminal_status: 4,
            clear_terminal_on_ack: false,
            sample_state_on_ack: false,
            post_ack_change: None,
            post_retirement_change: None,
            fault_header_writeback: false,
            shader_code: None,
            shader_skip: false,
            shader_code_corrupt: false,
            sampled_defect: 0,
            vertex_scope: false,
            vertex_defect: 0,
            raster_scope: false,
            raster_defect: 0,
            scanout_tables: None,
            scanout_pixels: None,
            scanout_defect: 0,
            scanout_jobs: 0,
        }
    }
    fn reg(&self, r: u16) -> u32 {
        self.regs.get(&r).copied().unwrap_or(0)
    }
    fn raster_job(&mut self, vertex: bool) {
        let slot = if vertex { 0x80 } else { 0 };
        let head = u64::from(self.reg(0x1840 + slot));
        assert_eq!(self.reg(0x150), 1);
        if self.raster_defect == 12 && head == 0x1000c0 {
            self.regs.insert(0x1860 + slot, 1);
            self.regs.insert(0x1010, 2);
            return;
        }
        if self.raster_defect == 17 && head == 0x1000c0 {
            self.regs.insert(0x1860 + slot, 0);
            self.regs.insert(0x1010, 0);
            self.regs.insert(0x1824 + slot, 0x60);
            self.regs.insert(0x1000, 2 << 16);
            return;
        }
        raster_model::execute(
            &mut self.ram.borrow_mut(),
            &mut self.shader_code.as_ref().unwrap().borrow_mut(),
            head,
            self.raster_defect,
        );
        self.regs.insert(0x1860 + slot, 0);
        self.regs.insert(0x1010, 0);
        self.regs.insert(0x1824 + slot, 0);
        self.regs.insert(0x1000, if vertex { 2 } else { 1 });
    }
    fn job(&mut self) {
        if let Some(tables) = &self.scanout_tables
            && self.ram.borrow()[3 * 512 + 2] & 3 == 3
        {
            self.scanout_jobs += 1;
            if self.scanout_defect == 10 {
                self.regs.insert(0x1860, 1);
                self.regs.insert(0x1010, 1);
                return;
            }
            scanout_model::execute(
                &mut self.ram.borrow_mut(),
                &mut tables.borrow_mut(),
                &mut self.scanout_pixels.as_ref().unwrap().borrow_mut(),
                u64::from(self.reg(0x1840)),
                self.scanout_defect,
            );
            self.regs.insert(0x1860, 0);
            self.regs.insert(0x1010, 0);
            self.regs.insert(0x1824, 0);
            self.regs.insert(0x1000, 1);
            return;
        }
        self.regs.insert(0x1860, 1);
        self.regs.insert(0x1010, 1);
        if self.stalled {
            return;
        }
        if self.fault {
            self.regs.insert(0x2000, 1);
            self.regs.insert(0x241c, 0xc3);
            return;
        }
        let mut words = self.ram.borrow_mut();
        let at = translate(&words, u64::from(self.reg(0x1840)), true).unwrap();
        assert_eq!(words[at + 3], 0); // no chained job pointer
        let kind = (words[at + 2] >> 1) & 127;
        assert!(matches!(kind, 1 | 2 | 9));
        if kind == 2 {
            assert_eq!(words[at + 5], 7);
            if self.negative && translate(&words, words[at + 4], true).is_none() {
                let address = words[at + 4];
                let status = if translate(&words, address, false).is_some() {
                    0x7c0003c8
                } else {
                    0x7c0003c3
                };
                self.regs.insert(
                    0x2000,
                    if self.negative_defect == 1 {
                        0x10001
                    } else {
                        1
                    },
                );
                self.regs.insert(
                    0x241c,
                    status ^ if self.negative_defect == 2 { 0x300 } else { 0 },
                );
                self.regs.insert(
                    0x2420,
                    address as u32 ^ u32::from(self.negative_defect == 3),
                );
                self.regs.insert(0x2424, 0);
                if self.negative_defect != 4 {
                    self.negative_events.set(self.negative_events.get() + 1);
                }
                if self.negative_defect == 5 {
                    words[6 * 512] ^= 1;
                }
                return;
            }
            let target = translate(&words, words[at + 4], true).unwrap();
            words[target] = words[at + 6] ^ u64::from(self.wrong_value);
        }
        if kind == 9 {
            if self.clear_fault {
                self.regs.insert(0x2000, 1);
                self.regs.insert(0x241c, 0xc3);
                return;
            }
            let fb = translate(&words, words[at + 5] & !63, false).unwrap();
            let width = (words[fb + 4] & 65535) + 1;
            let height = ((words[fb + 4] >> 16) & 65535) + 1;
            assert_eq!(words[fb + 7], 0); // no tiler work
            let fragment = words[fb + 3] != 0;
            let sampled = fragment && words[5 * 512 + 257] == 0x00010000_00010001;
            let effects = fragment && words[5 * 512 + 257] == 0x00080000_00010001;
            let materials = effects && words[5 * 512 + 258] == 0x00910a01;
            if fragment {
                assert_eq!(words[fb], 1);
                assert_eq!(words[4 * 512 + 259], shader_code::CODE_PA | 0x4d);
                assert_eq!(
                    words[4 * 512 + 257],
                    if sampled || effects {
                        shader_code::DATA_PA | (1 << 54) | 0x4d
                    } else {
                        2
                    }
                );
                for idx in [260, 261] {
                    assert_eq!(words[4 * 512 + idx], 2); // unmapped neighbours
                }
                let code = self.shader_code.as_ref().unwrap();
                let mut code = code.borrow_mut();
                let kind = if materials {
                    shader_code::Kind::Materials
                } else if effects {
                    shader_code::Kind::Effects
                } else if sampled {
                    shader_code::Kind::Sampled
                } else {
                    shader_code::Kind::Flat
                };
                for program in kind.programs() {
                    let start = 512 + program.offset / 8;
                    let bytes: Vec<u8> = code[start..start + program.code.len() / 8]
                        .iter()
                        .flat_map(|v| v.to_le_bytes())
                        .collect();
                    assert_eq!(bytes, program.code);
                }
                if self.shader_code_corrupt {
                    let last = code.len() - 1;
                    code[last] ^= 1;
                    self.shader_code_corrupt = false;
                }
                let expected: Vec<u64> = if materials {
                    include_bytes!("../src/gpu/shaders/compositor-materials.bindings")
                        .chunks_exact(8)
                        .map(|v| u64::from_le_bytes(v.try_into().unwrap()))
                        .collect()
                } else {
                    (if effects {
                        include_str!("../../reference/gpu-compositor-effects.hex")
                    } else if sampled {
                        include_str!("../../reference/gpu-sampled-fragment.hex")
                    } else {
                        include_str!("../../reference/gpu-flat-fragment.hex")
                    })
                    .split_whitespace()
                    .map(|v| u64::from_str_radix(v, 16).unwrap())
                    .collect()
                };
                // Headers already completed are mutable; all descriptor bindings
                // are independently generated from the exact pinned v6 XML.
                assert_eq!(&words[5 * 512 + 24..6 * 512], &expected[24..]);
            }
            let base = words[fb + 20];
            let stride = words[fb + 21] & 0xffffffff;
            let clear = words[fb + 22];
            let color = if fragment && !self.shader_skip {
                0xffff00ff_ffff00ff
            } else {
                clear
            };
            assert!(matches!(
                (width, height, stride),
                (17, 17, 128) | (13, 19, 64)
            ));
            assert_eq!(clear, words[fb + 23]);
            // Independent tile traversal using the encoded job bounds. Wrong
            // tile bounds leave sentinels unchanged even with a valid FBD.
            let bounds = words[at + 4];
            let (min_x, min_y) = (bounds & 65535, (bounds >> 16) & 65535);
            let (max_x, max_y) = ((bounds >> 32) & 65535, bounds >> 48);
            assert!(max_x < 2 && max_y < 2);
            for ty in min_y..=max_y {
                for tx in min_x..=max_x {
                    if self.clear_skip_last_tile && tx == max_x && ty == max_y {
                        continue;
                    }
                    for y in (ty * 16)..((ty + 1) * 16).min(height) {
                        for x in (tx * 16)..((tx + 1) * 16).min(width) {
                            let address = base + y * stride + x * 4;
                            let target = translate(&words, address & !7, true).unwrap();
                            let shift = (address & 4) * 8;
                            let pixel = (if effects && !self.shader_skip {
                                effects_from_bindings(
                                    &words,
                                    &self.shader_code.as_ref().unwrap().borrow(),
                                    fb,
                                    x,
                                    y,
                                    self.sampled_defect,
                                    materials,
                                )
                            } else if sampled && !self.shader_skip {
                                sample_from_bindings(
                                    &words,
                                    &self.shader_code.as_ref().unwrap().borrow(),
                                    fb,
                                    x,
                                    y,
                                    self.sampled_defect,
                                )
                            } else {
                                color & 0xffffffff
                            }) ^ u64::from(
                                self.clear_wrong_pixel && y == height - 1 && x == width - 1,
                            );
                            words[target] =
                                (words[target] & !(0xffffffff << shift)) | (pixel << shift);
                        }
                    }
                }
            }
            if self.clear_corrupt_row_padding {
                let address = base + (height - 1) * stride + width * 4;
                let target = translate(&words, address & !7, true).unwrap();
                words[target] ^= 1 << ((address & 4) * 8);
            }
            if self.clear_corrupt_padding {
                words[6 * 512] ^= 1;
                self.clear_corrupt_padding = false;
            }
            if (sampled || effects) && self.sampled_defect == 3 && base == 0x102100 {
                self.shader_code.as_ref().unwrap().borrow_mut()[1024 + 32] ^= 1;
            }
        }
        if !self.stale_header {
            words[at] = 1;
        }
        self.regs.insert(0x1860, 0);
        self.regs.insert(0x1010, 0);
        self.regs.insert(0x1824, self.job_status);
        if !self.no_done {
            self.regs.insert(0x1000, 1);
        }
    }
}
// This is a descriptor/retirement model, not an emulator of the Bifrost ISA.
// Decode the buffers and interpolate sample coordinates instead of copying the
// native owner's expected-pixel function. Hardware executes the actual code.
fn sample_from_bindings(words: &[u64], code: &[u64], fb: usize, x: u64, y: u64, defect: u8) -> u64 {
    let read = |va| words[translate(words, va, false).unwrap()];
    let dcd = words[fb + 3];
    let texture = read(dcd + 32);
    let dimensions = read(texture) >> 32;
    let width = (dimensions & 65535) + 1;
    let height = (dimensions >> 16) + 1;
    let surface = read(texture + 16);
    let source = read(surface);
    let stride = read(surface + 8) & 0xffffffff;
    let attributes = read(dcd + 80);
    let coords = read(attributes) & !63;
    let coord = |v: u64, c: u64| {
        let value = read(coords + v * 16);
        f32::from_bits((value >> (c * 32)) as u32) as f64
    };
    let fx = (x as f64 + 0.5) / width as f64;
    let fy = (y as f64 + 0.5) / height as f64;
    let interpolate = |c| {
        (1. - fy) * ((1. - fx) * coord(0, c) + fx * coord(1, c))
            + fy * ((1. - fx) * coord(2, c) + fx * coord(3, c))
    };
    let sx = ((interpolate(0) as u64) + u64::from(defect == 1)).min(width - 1);
    let sy = (interpolate(1) as u64).min(height - 1);
    let address = source + sy * stride + sx * 4;
    let leaf = words[4 * 512 + (address as usize >> 12) % 512];
    assert_eq!(leaf, shader_code::DATA_PA | (1 << 54) | 0x4d);
    let source_index = ((shader_code::DATA_PA - shader_code::BASE + (address & 4095)) / 8) as usize;
    let rgba = code[source_index] >> ((address & 4) * 8);
    let ubo = read(dcd + 24);
    let uniform = read(ubo) >> 8;
    let mut result = 0;
    for c in 0..4 {
        let factor = (read(uniform + (c / 2) * 8) >> ((c % 2) * 32)) as u32;
        assert!(factor == 0 || factor == 0x3f800000);
        if factor != 0 || defect == 2 {
            result |= ((rgba >> (c * 8)) & 255) << (c * 8);
        }
    }
    result
}
// Independent scalar execution of the two system TGSI algorithms. This reads
// native descriptor buffers, never the driver's expected pixels. It is not a
// machine-code emulator; physical execution remains a separate qualification.
/// Independent scalar material equations, fed by decoded GPU bindings. The
/// embedded expected pixels come instead from the actual TGSI host interpreter.
fn material_from_bindings(
    ui: bool,
    input: &impl Fn(u64, u64) -> f64,
    sample: &impl Fn(f64, f64, usize) -> f64,
    aa: f64,
    clear: u64,
    defect: u8,
) -> u64 {
    let (w, h) = (input(1, 2), input(1, 3));
    let (px, py) = (input(0, 0) * w, input(0, 1) * h);
    if px + input(1, 0) < input(6, 0)
        || py + input(1, 1) < input(6, 1)
        || px + input(1, 0) > input(6, 2)
        || py + input(1, 1) > input(6, 3)
    {
        return clear;
    }
    let radius = if defect == 1 { 0. } else { input(4, 0) };
    let (dx, dy) = (px - w * 0.5, py - h * 0.5);
    let (qx, qy) = (dx.abs() - w * 0.5 + radius, dy.abs() - h * 0.5 + radius);
    let (ox, oy) = (qx.max(0.), qy.max(0.));
    let length = (ox * ox + oy * oy).max(1e-12).sqrt();
    let distance = length + qx.max(qy).min(0.) - radius;
    let coverage = (0.5 - distance * aa).clamp(0., 1.);
    let mut rgba = [0.; 4];
    if ui {
        let t = if defect == 2 { 0. } else { input(0, 1) };
        for (c, value) in rgba.iter_mut().enumerate() {
            *value = ((1. - t) * input(2, c as u64) + t * input(3, c as u64)) * 255.;
        }
        rgba[3] *= coverage;
    } else {
        if coverage < 1e-12 {
            return clear;
        }
        let border = (1. - (-distance).max(0.) / input(4, 2)).clamp(0., 1.);
        let (u, v) = (
            input(0, 0) * input(7, 2) + input(7, 0),
            input(0, 1) * input(7, 3) + input(7, 1),
        );
        let (sx, sy) = (input(7, 2) / w, input(7, 3) / h);
        let mut normal = if ox * ox + oy * oy > 1e-12 {
            (ox / length, oy / length)
        } else if qx >= qy {
            (1., 0.)
        } else {
            (0., 1.)
        };
        normal.0 *= if dx >= 0. { 1. } else { -1. };
        normal.1 *= if dy >= 0. { 1. } else { -1. };
        let incidence = border * border * 0.98;
        let cos_i = (1. - incidence * incidence).sqrt();
        let eta = 2. / 3.;
        let cos_t = (1. - incidence * incidence * eta * eta).sqrt();
        let bend = cos_t - eta * cos_i;
        let offset = if defect == 4 {
            0.
        } else {
            bend / (eta + bend * cos_i) * incidence * input(4, 1)
        };
        let reflection = (1. - cos_i).powi(5) * 0.96 * input(4, 3);
        let light = (-0.6 * normal.0 - 0.8 * normal.1).clamp(0., 1.).powi(4) * 0.75 + 0.25;
        for (c, value) in rgba.iter_mut().enumerate().take(3) {
            let raw = sample(
                (u - normal.0 * offset * sx).clamp(0., 1.),
                (v - normal.1 * offset * sy).clamp(0., 1.),
                c,
            );
            let tinted = (1. - input(5, 0)) * raw + input(5, 0) * input(2, c as u64) * 255.;
            let reflected = sample(
                (u + normal.0 * input(4, 2) * 1.5 * sx).clamp(0., 1.),
                (v + normal.1 * input(4, 2) * 1.5 * sy).clamp(0., 1.),
                c,
            );
            *value =
                (1. - reflection) * tinted + reflection * ((1. - light) * reflected + light * 255.);
        }
        rgba[3] = input(2, 3) * 255. * coverage;
    }
    if defect == 6 {
        rgba[0] += 4.;
    }
    rgba.into_iter().enumerate().fold(0, |out, (c, v)| {
        out | ((v.round_ties_even().clamp(0., 255.) as u64) << (c * 8))
    })
}

fn effects_from_bindings(
    words: &[u64],
    code: &[u64],
    fb: usize,
    x: u64,
    y: u64,
    defect: u8,
    materials: bool,
) -> u64 {
    let read = |va| words[translate(words, va & !7, false).unwrap()];
    let float = |va| f32::from_bits((read(va) >> ((va & 4) * 8)) as u32) as f64;
    let dcd = words[fb + 3];
    let width = (words[fb + 4] & 65535) + 1;
    let height = ((words[fb + 4] >> 16) & 65535) + 1;
    let is_layer = width == 17;
    let buffers = read(dcd + 80);
    let attributes = read(dcd + 88);
    let fx = (x as f64 + 0.5) / width as f64;
    let fy = (y as f64 + 0.5) / height as f64;
    let input = |slot: u64, c: u64| {
        let desc = read(attributes + slot * 8);
        let buffer = buffers + (desc & 511) * 16;
        let base = read(buffer) & !63;
        let stride = read(buffer + 8) & 0xffffffff;
        let offset = desc >> 32;
        let get = |v| float(base + stride * v + offset + c * 4);
        (1. - fy) * ((1. - fx) * get(0) + fx * get(1)) + fy * ((1. - fx) * get(2) + fx * get(3))
    };
    let px = input(0, 0) * input(1, 2) + input(1, 0);
    let py = input(0, 1) * input(1, 3) + input(1, 1);
    if is_layer
        && !materials
        && defect != 1
        && (px < input(6, 0) || py < input(6, 1) || px > input(6, 2) || py > input(6, 3))
    {
        return words[fb + 22] & 0xffffffff;
    }
    let u = input(0, 0) * input(7, 2) + input(7, 0);
    let v = input(0, 1) * input(7, 3) + input(7, 1);
    let texture = read(dcd + 32);
    let dimensions = read(texture) >> 32;
    let tw = ((dimensions & 65535) + 1) as f64;
    let th = ((dimensions >> 16) + 1) as f64;
    let sampler = read(read(dcd + 40));
    let nearest = sampler & (1 << 28) != 0;
    let normalized = sampler & (1 << 25) != 0 && defect != 5;
    let surface = read(texture + 16);
    let source = read(surface);
    let stride = read(surface + 8) & 0xffffffff;
    let texel = |x: usize, y: usize, c: usize| {
        let addr = source + y as u64 * stride + x as u64 * 4;
        assert_eq!(
            words[4 * 512 + (addr as usize >> 12) % 512],
            shader_code::DATA_PA | (1 << 54) | 0x4d
        );
        let at = ((shader_code::DATA_PA - shader_code::BASE + (addr & 4095)) / 8) as usize;
        ((code[at] >> ((addr & 4) * 8 + c as u64 * 8)) & 255) as f64
    };
    let sample = |u: f64, v: f64, c| {
        let tx = if normalized { u * tw } else { u };
        let ty = if normalized { v * th } else { v };
        if nearest {
            return texel(
                tx.floor().clamp(0., tw - 1.) as usize,
                ty.floor().clamp(0., th - 1.) as usize,
                c,
            );
        }
        let tx = (tx - 0.5).clamp(0., tw - 1.);
        let ty = (ty - 0.5).clamp(0., th - 1.);
        let (ix, iy) = (tx.floor() as usize, ty.floor() as usize);
        let (dx, dy) = (tx - ix as f64, ty - iy as f64);
        let nx = (ix + 1).min(tw as usize - 1);
        let ny = (iy + 1).min(th as usize - 1);
        (1. - dy) * ((1. - dx) * texel(ix, iy, c) + dx * texel(nx, iy, c))
            + dy * ((1. - dx) * texel(ix, ny, c) + dx * texel(nx, ny, c))
    };
    if materials {
        let aa = float(read(read(dcd + 24)) >> 8);
        return material_from_bindings(
            is_layer,
            &input,
            &sample,
            aa,
            words[fb + 22] & 0xffffffff,
            defect,
        );
    }
    let mut result = 0;
    for c in 0..4 {
        let value = if is_layer {
            sample(u, v, c) * if defect == 2 { 1. } else { input(2, 3) }
        } else {
            let uniforms = read(read(dcd + 24)) >> 8;
            let step = if defect == 4 { 0. } else { float(uniforms) };
            let mut accum = sample(u, v, c) * 0.0518933119;
            for (delta, weight) in [
                (1.4941408932, 0.1017861975),
                (3.4863315314, 0.0941655724),
                (5.4785288375, 0.0818574009),
                (7.4707366066, 0.0668630488),
                (9.4629586132, 0.0513188194),
                (11.4551986043, 0.0370108599),
                (13.4474602919, 0.0250809199),
                (15.4397473464, 0.0159705252),
            ] {
                accum += (sample(u + step * delta, v, c) + sample(u - step * delta, v, c)) * weight;
            }
            accum + if defect == 6 && c == 0 { 4. } else { 0. }
        };
        result |= (value.round_ties_even().clamp(0., 255.) as u64) << (c * 8);
    }
    result
}
impl Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        self.reads += 1;
        let mut value = self.reg(r.offset());
        if matches!(r.offset(), 0x1858 | 0x18d8) {
            if self.priority_raz {
                value &= !0x80000;
            }
            value ^= self.config_read_xor;
        }
        Ok(value)
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        assert!(if self.negative {
            r.permits_fault_write(v)
        } else if self.scanout_tables.is_some() {
            if self
                .scanout_tables
                .as_ref()
                .is_some_and(|t| t.borrow().len() == 4096)
            {
                r.permits_stream_write(v)
            } else {
                r.permits_scanout_write(v)
            }
        } else if self.raster_scope {
            r.permits_raster_write(v)
        } else if self.vertex_scope {
            r.permits_vertex_write(v)
        } else {
            r.permits_dma_write(v)
        });
        let at = r.offset();
        self.writes.push((at, v));
        let failed = self.writes.len() == self.fail;
        if failed && !self.after {
            return Err(Error::Transport);
        }
        match at {
            0x1a0 => {
                self.regs.insert(0x160, 1);
            }
            0x180 => {
                self.regs.insert(0x140, 3);
            }
            0x190 => {
                self.regs.insert(0x150, 1);
            }
            0x1d0 => {
                assert_eq!(self.reg(0x1010), 0);
                if self.raster_defect != 13 {
                    self.regs.insert(0x150, 0);
                }
            }
            0x1c0 => {
                assert_eq!(self.reg(0x1010), 0);
                self.regs.insert(0x140, 0);
            }
            0x1e0 => {
                assert_eq!(self.reg(0x1010), 0);
                assert_eq!(self.reg(0x140), 0);
                self.regs.insert(0x160, 0);
                if self.negative_events.get() != 0
                    && let Some((reg, value)) = self.post_retirement_change.take()
                {
                    self.regs.insert(reg, value);
                }
            }
            0x24 => {
                if !self.stale {
                    let n = self.reg(0x20) & !v;
                    self.regs.insert(0x20, n);
                }
            }
            0x30 => {
                if !self.no_flush {
                    let n = self.reg(0x20) | 0x20000;
                    self.regs.insert(0x20, n);
                }
                if self.corrupt {
                    self.ram.borrow_mut()[dma_image::WORDS - 1] ^= 1;
                    self.corrupt = false;
                }
            }
            0x1004 => {
                let n = self.reg(0x1000) & !v;
                self.regs.insert(0x1000, n);
                if v == 0x10000 {
                    // Physical MMU-02 leaves TERMINATED in JS_STATUS after ACK.
                    if self.clear_terminal_on_ack {
                        self.regs.insert(0x1824, 0);
                    }
                    if self.sample_state_on_ack {
                        self.regs.insert(0x1010, 0);
                    }
                    if let Some((reg, value)) = self.post_ack_change {
                        self.regs.insert(reg, value);
                    }
                }
            }
            0x1820 => {
                assert_eq!(v, if self.reg(0x1858) & 0x800 != 0 { 7 } else { 5 });
                assert_eq!(self.reg(0x2000), 1);
                assert_ne!(self.reg(0x2400), 0);
                self.stopped = true;
            }
            0x2004 => {
                assert!(self.stopped);
                assert_eq!(v, 1);
                assert_eq!(self.reg(0x2400), 0);
                self.regs.insert(0x2000, 0);
                if self.negative_defect == 6 {
                    return Ok(());
                }
                self.regs.insert(0x1000, 0x10000);
                if !self.sample_state_on_ack {
                    self.regs.insert(0x1010, 0);
                }
                self.regs.insert(0x1860, 0);
                self.regs.insert(0x1824, self.terminal_status);
                self.ram.borrow_mut()[5 * 512] = match self.negative_defect {
                    7 => 8,
                    8 => 1,
                    _ if self.fault_header_writeback => u64::from(self.terminal_status),
                    _ => 0,
                };
                if self.negative_defect == 9 {
                    self.ram.borrow_mut()[5 * 512 + 1] = u64::from(self.reg(0x2420));
                }
                self.stopped = false;
            }
            0x1860 if self.raster_scope && self.reg(0x1840) == 0x1001c0 => self.raster_job(false),
            0x1860 => self.job(),
            0x18e0 if self.raster_scope => self.raster_job(true),
            0x18e0 => {
                self.regs.insert(0x18e0, 1);
                self.regs.insert(0x1010, 2);
                if self.vertex_defect == 7 {
                    return Ok(());
                }
                let mut w = self.ram.borrow_mut();
                let code = self.shader_code.as_ref().unwrap();
                vertex_model::execute(
                    &mut w,
                    &code.borrow(),
                    u64::from(self.reg(0x18c0)),
                    self.vertex_defect,
                );
                if self.vertex_defect == 6 && self.reg(0x18c0) == 0x100100 {
                    code.borrow_mut()[1024] ^= 1;
                }
                let at = translate(&w, u64::from(self.reg(0x18c0)), true).unwrap();
                if self.vertex_defect != 9 {
                    w[at] = 1;
                }
                self.regs.insert(0x18e0, 0);
                self.regs.insert(0x1010, 0);
                self.regs.insert(0x18a4, 0);
                self.regs
                    .insert(0x1000, if self.vertex_defect == 8 { 1 } else { 2 });
            }
            0x2418 => {
                if self.stuck_as {
                    self.regs.insert(0x2428, 1);
                }
            }
            0x2400 | 0x2404 | 0x2408 | 0x240c | 0x2410 | 0x2414 | 0x1840 | 0x1844 | 0x1850
            | 0x1854 | 0x1858 | 0x1870 | 0x18c0 | 0x18c4 | 0x18d0 | 0x18d4 | 0x18d8 | 0x18f0 => {
                self.regs.insert(at, v);
            }
            _ => panic!("unscoped write"),
        }
        if failed {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
fn fixture() -> (Ram, Bus, Clock) {
    let ram = Rc::new(RefCell::new(vec![0; dma_image::WORDS]));
    (
        Ram(ram.clone()),
        Bus::new(ram),
        Clock {
            ticks: 0,
            frozen: false,
        },
    )
}
fn run(ram: &mut Ram, b: &mut Bus, c: &mut Clock) -> dma::Report {
    let mut image = Image::prepare(claim(), ram, 0x0123456789abcdef).unwrap();
    dma::run(b, c, &mut image, 13_000_000)
}
#[test]
fn tables_map_exactly_two_owned_pages_and_no_guard_firmware_or_table_alias() {
    let (mut ram, b, _) = fixture();
    let _image = Image::prepare(claim(), &mut ram, 0x0123456789abcdef).unwrap();
    let w = b.ram.borrow();
    for va in (0..0x200000u64).step_by(4096) {
        let result = translate(&w, va, true);
        assert_eq!(result.is_some(), matches!(va, 0x100000 | 0x102000));
    }
    for va in [
        0x40000000,
        0x48011000,
        0x48015000,
        0x7f140000,
        1 << 48,
        u64::MAX,
    ] {
        assert!(translate(&w, va, true).is_none());
    }
    let golden: Vec<u64> = include_str!("../../reference/gpu-dma-jobs.hex")
        .split_whitespace()
        .map(|x| u64::from_str_radix(x, 16).unwrap())
        .collect();
    assert_eq!(&w[5 * 512..5 * 512 + 24], golden);
    assert_eq!(w[6 * 512], !0x4e640029cefb98de);
}
#[test]
fn reservation_rejects_collisions_and_foreign_regions_before_publication() {
    let owner = Region::new(0x40080000, 0xc800000).unwrap();
    for area in [
        Region::new(dma_image::BASE - 1, 2).unwrap(),
        Region::new(dma_image::BASE + dma_image::BYTES as u64 - 1, 1).unwrap(),
        Region {
            start: u64::MAX,
            size: 3,
        },
    ] {
        assert!(Arena::claim(owner, [area]).is_err());
    }
    assert!(Arena::claim(Region::new(dma_image::BASE, 4096).unwrap(), []).is_err());
    let (mut ram, _, _) = fixture();
    ram.0.borrow_mut().pop();
    assert!(Image::prepare(claim(), &mut ram, 0).is_err());
}
#[test]
fn real_command_emulation_changes_only_headers_and_two_results_then_retires() {
    let (mut ram, mut b, mut c) = fixture();
    let r = run(&mut ram, &mut b, &mut c);
    assert_eq!(r.code(), 0x30f);
    assert!(r.safe_to_close());
    assert_eq!(r.submitted, 3);
    assert_eq!(r.result, r.expected);
    assert_ne!(r.result[0], r.result[1]);
    let as_flush = b.writes.iter().position(|&x| x == (0x2418, 5)).unwrap();
    let retire = b.writes.iter().position(|&x| x == (0x2400, 0)).unwrap();
    let shader_off = b.writes.iter().position(|&x| x == (0x1c0, 3)).unwrap();
    let l2_off = b.writes.iter().position(|&x| x == (0x1e0, 1)).unwrap();
    assert!(as_flush < shader_off && shader_off < retire && retire < l2_off);
}
#[test]
fn priority_hint_may_read_zero_but_every_other_config_bit_blocks_start() {
    for priority_raz in [false, true] {
        let (mut ram, mut b, mut c) = fixture();
        b.priority_raz = priority_raz;
        assert_eq!(run(&mut ram, &mut b, &mut c).code(), 0x30f);
        for bit in 0..32 {
            if bit == 19 {
                continue;
            }
            let (mut ram, mut b, mut c) = fixture();
            b.priority_raz = priority_raz;
            b.config_read_xor = 1 << bit;
            let r = run(&mut ram, &mut b, &mut c);
            assert_eq!(r.error, Some(Error::Readback), "bit {bit}");
            assert_eq!(r.submitted, 0);
            assert!(!b.writes.contains(&(0x1860, 1)));
            assert!(r.safe_to_close());
            assert_eq!(r.last_register, 0x13041858);
        }
    }
}
#[test]
fn done_event_idle_slot_and_descriptor_writeback_are_separate_required_proofs() {
    for status in [1, 2, 3, 4, 8, 0x40, u32::MAX] {
        let (mut ram, mut b, mut c) = fixture();
        b.job_status = status;
        let r = run(&mut ram, &mut b, &mut c);
        assert_eq!(
            r.error,
            Some(if status == u32::MAX {
                Error::Transport // all-ones MMIO is rejected before status decoding
            } else {
                Error::Readback
            })
        );
        assert_eq!(r.job_status, status);
        assert_eq!(r.completed, 0);
        assert_eq!(r.submitted, 1);
        assert!(!r.safe_to_close());
        assert!(!b.writes.contains(&(0x2400, 0)));
        assert!(!b.writes.contains(&(0x1e0, 1)));
    }
    let (mut ram, mut b, mut c) = fixture();
    b.stale_header = true;
    let r = run(&mut ram, &mut b, &mut c);
    assert_eq!(r.job_status, 0);
    assert_eq!(r.completed, 3);
    assert_eq!(r.error, Some(Error::Memory));
    assert_eq!(r.mismatch.unwrap().byte_offset, 5 * 4096);
    assert!(!r.verified);
    assert!(r.safe_to_close());
}
#[test]
fn every_interrupted_write_retains_uncertain_dma_and_never_claims_success() {
    let (mut ram, mut b, mut c) = fixture();
    assert_eq!(run(&mut ram, &mut b, &mut c).code(), 0x30f);
    for fail in 1..=b.writes.len() {
        for after in [false, true] {
            let (mut ram, mut broken, mut c) = fixture();
            broken.fail = fail;
            broken.after = after;
            let r = run(&mut ram, &mut broken, &mut c);
            assert_ne!(r.code(), 0x30f, "failure {fail} after={after}");
            if !r.quiescent {
                assert!(!broken.writes.contains(&(0x2400, 0)));
                assert!(!broken.writes.contains(&(0x1e0, 1)));
            }
        }
    }
}
#[test]
fn stalls_faults_stale_completion_and_frozen_or_wrapping_clocks_are_bounded() {
    for mode in 0..7 {
        let (mut ram, mut b, mut c) = fixture();
        match mode {
            0 => b.stalled = true,
            1 => b.fault = true,
            2 => b.stuck_as = true,
            3 => b.no_flush = true,
            4 => {
                b.stale = true;
                b.regs.insert(0x20, 0x20000);
            }
            5 => {
                b.stalled = true;
                c.ticks = u64::MAX - 3000;
            }
            _ => b.no_done = true,
        }
        c.frozen = mode < 5;
        let r = run(&mut ram, &mut b, &mut c);
        assert_ne!(r.code(), 0x30f);
        assert!(!r.safe_to_close());
        assert!(b.reads < 2_000_000);
    }
}
#[test]
fn wrong_result_and_guard_damage_never_qualify_dma() {
    for corrupt in [false, true] {
        let (mut ram, mut b, mut c) = fixture();
        b.corrupt = corrupt;
        b.wrong_value = !corrupt;
        let r = run(&mut ram, &mut b, &mut c);
        assert_eq!(r.error, Some(Error::Memory));
        let mismatch = r.mismatch.unwrap();
        assert_eq!(mismatch.byte_offset, if corrupt { 32760 } else { 24576 });
        assert_ne!(mismatch.observed, mismatch.expected);
        assert!(!r.verified);
        assert!(r.safe_to_close());
    }
}
#[test]
fn wrong_identity_busy_as_or_mutated_image_is_refused_before_any_write() {
    for mode in 0..4 {
        let (mut ram, mut b, mut c) = fixture();
        match mode {
            0 => {
                b.regs.insert(0, 0x60000000);
            }
            1 => {
                b.regs.insert(0x2500, 0x123);
            }
            2 => {
                b.regs.insert(0x1860, 1);
            }
            _ => {}
        }
        let mut image = Image::prepare(claim(), &mut ram, 0).unwrap();
        if mode == 3 {
            b.ram.borrow_mut()[512] ^= 8;
        }
        let r = dma::run(&mut b, &mut c, &mut image, 13_000_000);
        assert!(r.error.is_some());
        assert!(b.writes.is_empty());
    }
}
#[test]
fn pixels_reuse_only_retired_memory_and_match_independent_v6_descriptors() {
    let (mut ram, mut b, mut c) = fixture();
    let mut image = Image::prepare(claim(), &mut ram, 0x0123456789abcdef).unwrap();
    let (memory, pixels) = dma::run_with_clear(&mut b, &mut c, &mut image, 13_000_000);
    assert_eq!(memory.code(), 0x30f);
    let pixels = pixels.unwrap();
    assert_eq!(pixels.code(), 0x30f);
    assert_ne!(pixels.result[0], pixels.result[1]);
    assert_eq!(pixels.result, [0xff9f98f7ff9f98f7, 0xff606708ff606708]);
    let mut golden: Vec<u64> = include_str!("../../reference/gpu-clear-raster-v2.hex")
        .split_whitespace()
        .map(|x| u64::from_str_radix(x, 16).unwrap())
        .collect();
    for index in [0, 8, 16] {
        golden[index] = 1;
    }
    assert_eq!(&b.ram.borrow()[5 * 512..6 * 512], golden);
    let configs: Vec<_> = b
        .writes
        .iter()
        .filter(|w| w.0 == 0x1858)
        .map(|w| w.1)
        .collect();
    assert_eq!(
        configs,
        [0x83b00, 0x83300, 0x83b00, 0x83300, 0x83b00, 0x83300]
    );
    let roots: Vec<_> = b
        .writes
        .iter()
        .enumerate()
        .filter(|(_, w)| **w == (0x2400, 0x48011007))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(roots.len(), 2);
    assert!(b.writes[roots[0]..roots[1]].contains(&(0x2400, 0)));
    assert!(b.writes[roots[0]..roots[1]].contains(&(0x1e0, 1)));
}
#[test]
fn failed_dma_never_republishes_pixels_and_pixel_faults_never_qualify() {
    for mode in 0..6 {
        let (mut ram, mut b, mut c) = fixture();
        b.wrong_value = mode == 0;
        b.clear_fault = mode == 1;
        b.clear_wrong_pixel = mode == 2;
        b.clear_corrupt_padding = mode == 3;
        b.clear_corrupt_row_padding = mode == 4;
        b.clear_skip_last_tile = mode == 5;
        let mut image = Image::prepare(claim(), &mut ram, 0).unwrap();
        let (memory, pixels) = dma::run_with_clear(&mut b, &mut c, &mut image, 13_000_000);
        if mode == 0 {
            assert_ne!(memory.code(), 0x30f);
            assert!(pixels.is_none());
            assert_eq!(
                b.ram.borrow()[5 * 512 + 32],
                0x4f47454e444d4100 ^ (5 * 512 + 32)
            );
        } else {
            assert_eq!(memory.code(), 0x30f);
            let r = pixels.unwrap();
            assert_ne!(r.code(), 0x30f);
            assert!(!r.verified);
            if mode == 1 {
                assert!(!r.safe_to_close());
            } else {
                assert!(r.safe_to_close());
                assert!(r.mismatch.is_some());
            }
        }
    }
}
#[test]
fn interruption_at_every_write_including_republication_cannot_report_pixel_success() {
    let (mut ram, mut b, mut c) = fixture();
    let mut image = Image::prepare(claim(), &mut ram, 0).unwrap();
    assert_eq!(
        dma::run_with_clear(&mut b, &mut c, &mut image, 13_000_000)
            .1
            .unwrap()
            .code(),
        0x30f
    );
    for fail in 1..=b.writes.len() {
        for after in [false, true] {
            let (mut ram, mut broken, mut c) = fixture();
            broken.fail = fail;
            broken.after = after;
            let mut image = Image::prepare(claim(), &mut ram, 0).unwrap();
            let (memory, pixels) = dma::run_with_clear(&mut broken, &mut c, &mut image, 13_000_000);
            assert!(memory.code() != 0x30f || pixels.is_none_or(|r| r.code() != 0x30f));
        }
    }
}

struct Delivery {
    mailbox: ogen_t40_port::gpu::job_event::Mailbox,
    ticket: u32,
    polls: usize,
    cancellations: usize,
    missing: bool,
    duplicate: bool,
    arm_failure: bool,
    cancel_failure: bool,
}
impl Delivery {
    fn new() -> Self {
        Self {
            mailbox: Default::default(),
            ticket: 0,
            polls: 0,
            cancellations: 0,
            missing: false,
            duplicate: false,
            arm_failure: false,
            cancel_failure: false,
        }
    }
}
impl dma::Completion for Delivery {
    fn arm(&mut self) -> Result<(), Error> {
        if self.arm_failure {
            return Err(Error::Transport);
        }
        self.polls = 0;
        self.ticket = self.mailbox.arm()?;
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, Error> {
        self.polls += 1;
        if self.polls == 2 && !self.missing {
            self.mailbox.interrupt(1);
            if self.duplicate {
                self.mailbox.interrupt(1);
            }
        }
        self.mailbox.ready(self.ticket)
    }
    fn retire(&mut self) -> Result<(), Error> {
        self.mailbox.retire(self.ticket)
    }
    fn cancel(&mut self) -> Result<(), Error> {
        self.cancellations += 1;
        self.mailbox.cancel();
        if self.cancel_failure {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
#[test]
fn observed_cpu_delivery_is_additional_to_exact_pixels_and_retirement() {
    let (mut ram, mut b, mut c) = fixture();
    let mut image = Image::prepare(claim(), &mut ram, 0x0123456789abcdef).unwrap();
    let mut delivery = Delivery::new();
    let (memory, pixels) =
        dma::run_with_completion(&mut b, &mut c, &mut image, 13_000_000, &mut delivery);
    assert_eq!(memory.code(), 0x30f);
    assert_eq!(pixels.unwrap().code(), 0x30f);
    assert_eq!(delivery.mailbox.received(), 6);
    assert_eq!(delivery.cancellations, 2);
}
#[test]
fn missing_duplicate_and_failed_delivery_never_start_second_batch() {
    for mode in 0..5 {
        let (mut ram, mut b, mut c) = fixture();
        c.frozen = mode == 1;
        let mut image = Image::prepare(claim(), &mut ram, 0).unwrap();
        let mut delivery = Delivery::new();
        delivery.missing = mode < 2;
        delivery.duplicate = mode == 2;
        delivery.arm_failure = mode == 3;
        delivery.cancel_failure = mode == 4;
        let (memory, pixels) =
            dma::run_with_completion(&mut b, &mut c, &mut image, 13_000_000, &mut delivery);
        assert_ne!(memory.code(), 0x30f);
        assert!(pixels.is_none());
        assert_eq!(delivery.cancellations, 1);
        if mode < 3 {
            assert!(!memory.safe_to_close());
            assert!(
                !b.writes.contains(&(0x2400, 0)),
                "uncertain DMA must retain AS and arena"
            );
        }
        if mode == 3 {
            assert!(!b.writes.contains(&(0x1860, 1)));
        }
        if mode == 4 {
            assert_eq!(memory.cleanup_error, Some(Error::Transport));
        }
    }
}

struct FaultWitness {
    events: Rc<Cell<u32>>,
    ticket: u32,
}
impl dma::Completion for FaultWitness {
    fn arm(&mut self) -> Result<(), Error> {
        self.ticket += 1;
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, Error> {
        Ok(self.events.get() == self.ticket)
    }
    fn retire(&mut self) -> Result<(), Error> {
        if self.events.get() == self.ticket {
            Ok(())
        } else {
            Err(Error::Fault)
        }
    }
    fn cancel(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
fn fault_batch(ram: &mut Ram, b: &mut Bus, c: &mut Clock) -> fault::Batch {
    b.negative = true;
    let mut image = Image::prepare(claim(), ram, 0x0123456789abcdef).unwrap();
    let mut witness = FaultWitness {
        events: b.negative_events.clone(),
        ticket: 0,
    };
    fault::run(b, c, &mut image, 13_000_000, &mut witness)
}
#[test]
fn real_page_walk_faults_preserve_data_then_restore_valid_dma() {
    let (mut ram, mut b, mut c) = fixture();
    let r = fault_batch(&mut ram, &mut b, &mut c);
    assert!(r.verified(), "{:?}", r.faults);
    assert!(r.safe_to_close());
    assert_eq!(b.negative_events.get(), 2);
    assert_eq!(r.faults[0].unwrap().lifecycle.mmu_fault, 0x7c0003c3);
    assert_eq!(r.faults[1].unwrap().lifecycle.mmu_fault, 0x7c0003c8);
    assert_eq!(r.before.expected, r.after.unwrap().expected);
    let chain: Vec<_> = b
        .writes
        .iter()
        .filter(|x| x.0 == 0x1858)
        .map(|x| x.1 & 0x800)
        .collect();
    assert_eq!(chain, [0x800, 0, 0x800, 0, 0x800, 0, 0x800, 0]);
    let stops: Vec<_> = b.writes.iter().filter(|x| x.0 == 0x1820).copied().collect();
    assert_eq!(stops, [(0x1820, 5), (0x1820, 7)]);
}
#[test]
fn terminal_status_is_retained_or_cleared_without_weakening_retirement() {
    for terminal in [4, 0x43] {
        for cleared in [false, true] {
            for writeback in [false, true] {
                let (mut ram, mut b, mut c) = fixture();
                b.terminal_status = terminal;
                b.clear_terminal_on_ack = cleared;
                b.sample_state_on_ack = true;
                b.fault_header_writeback = writeback;
                let r = fault_batch(&mut ram, &mut b, &mut c);
                assert!(
                    r.verified(),
                    "terminal={terminal:x}, cleared={cleared}: {:?}",
                    r.faults
                );
                for fault in r.faults.into_iter().flatten() {
                    assert_eq!(fault.lifecycle.job_status, terminal);
                    assert_eq!(
                        fault.header[0],
                        if writeback { u64::from(terminal) } else { 0 }
                    );
                }
                assert_eq!(r.after.unwrap().completed, 3);
            }
        }
    }
}
#[test]
fn unexpected_status_or_live_state_after_ack_never_reuses_memory() {
    for change in [
        (0x1824, 8),
        (0x1824, 0x43),
        (0x1010, 1),
        (0x1860, 1),
        (0x2000, 1),
        (0x2400, 0x48011007),
        (0x2428, 1),
        (0x1000, 0x10000),
    ] {
        let (mut ram, mut b, mut c) = fixture();
        b.post_ack_change = Some(change);
        let r = fault_batch(&mut ram, &mut b, &mut c);
        assert!(!r.safe_to_close(), "{change:x?}");
        assert!(!r.verified());
        assert!(r.faults[1].is_none());
        assert!(r.after.is_none());
    }
}
#[test]
fn retired_status_is_scoped_to_the_immediately_preceding_slot_zero_job() {
    for change in [(0x1824, 8), (0x1824, 0x43), (0x18a4, 4), (0x1010, 1)] {
        let (mut ram, mut b, mut c) = fixture();
        b.post_retirement_change = Some(change);
        let r = fault_batch(&mut ram, &mut b, &mut c);
        assert_eq!(r.faults[0].unwrap().code(), 0x30f);
        let next = r.faults[1].unwrap();
        assert_eq!(next.lifecycle.phase, dma::Phase::Admission);
        assert_eq!(next.lifecycle.submitted, 0);
        assert!(next.lifecycle.error.is_some());
        assert!(r.after.is_none());
    }
    for status in [4, 0x43] {
        let (mut ram, mut b, mut c) = fixture();
        b.regs.insert(0x1824, status);
        let mut image = Image::prepare(claim(), &mut ram, 7).unwrap();
        let r = dma::run(&mut b, &mut c, &mut image, 13_000_000);
        assert_eq!(r.phase, dma::Phase::Admission);
        assert!(r.error.is_some());
        assert!(b.writes.is_empty());
    }
}
#[test]
fn wrong_fault_source_access_address_or_missing_irq_never_authorizes_reuse() {
    for defect in 1..=9 {
        let (mut ram, mut b, mut c) = fixture();
        b.negative_defect = defect;
        c.frozen = defect == 4;
        let r = fault_batch(&mut ram, &mut b, &mut c);
        assert!(!r.verified(), "defect {defect}");
        assert!(r.faults[1].is_none());
        assert!(r.after.is_none());
        assert!(b.reads < 800_000);
        if defect <= 4 || defect == 6 {
            assert!(!r.safe_to_close(), "unretired defect {defect}");
        }
    }
}
#[test]
fn fault_classifier_does_not_accept_read_execute_other_address_or_reason() {
    for case in [Case::Unmapped, Case::ReadOnly] {
        assert!(case.matches(case.exception() | 0x300, case.address()));
        for status in [
            0xc0,
            0xc1,
            0xc2,
            0xc9,
            0xd8,
            0x200 | case.exception(),
            0x100 | case.exception(),
            0x800 | 0x300 | case.exception(),
        ] {
            assert!(!case.matches(status, case.address()));
        }
        assert!(!case.matches(0x300 | case.exception(), case.address() + 8));
        assert!(case.matches(0xabcd0000 | 0x700 | case.exception(), case.address()));
    }
}
#[test]
fn every_fault_batch_write_interruption_fails_closed_before_and_after_apply() {
    let (mut ram, mut b, mut c) = fixture();
    assert!(fault_batch(&mut ram, &mut b, &mut c).verified());
    let writes = b.writes.len();
    for after in [false, true] {
        for fail in 1..=writes {
            let (mut ram, mut b, mut c) = fixture();
            b.fail = fail;
            b.after = after;
            let r = fault_batch(&mut ram, &mut b, &mut c);
            assert!(!r.verified(), "interrupted write {fail}, after={after}");
            if r.faults
                .iter()
                .flatten()
                .any(|r| !r.lifecycle.safe_to_close())
            {
                assert!(r.after.is_none());
            }
        }
    }
}

struct CodeRam(Words);
impl Memory for CodeRam {
    fn base(&self) -> u64 {
        shader_code::BASE
    }
    fn words(&self) -> usize {
        self.0.borrow().len()
    }
    fn read(&mut self, i: usize) -> Result<u64, RamError> {
        Ok(self.0.borrow()[i])
    }
    fn write(&mut self, i: usize, v: u64) -> Result<(), RamError> {
        self.0.borrow_mut()[i] = v;
        Ok(())
    }
    fn publish(&mut self) {}
}
struct ShaderCompletion;
impl dma::Completion for ShaderCompletion {
    fn arm_slot(&mut self, _slot: ogen_t40_port::gpu::job_event::Slot) -> Result<(), Error> {
        Ok(())
    }
    fn arm(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, Error> {
        Ok(true)
    }
    fn retire(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn cancel(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn native_quad_pipeline_retires_all_three_stages_and_rejects_memory_or_lifecycle_faults() {
    for defect in 0..=17 {
        let (mut ram, mut bus, mut clock) = fixture();
        bus.raster_scope = true;
        bus.raster_defect = defect;
        let kind = shader_code::Kind::Raster;
        let words = Rc::new(RefCell::new(vec![0; kind.bytes() / 8]));
        bus.shader_code = Some(words.clone());
        let mut code_ram = CodeRam(words);
        let arena =
            shader_code::Arena::claim_kind(Region::new(0x40080000, 0xc800000).unwrap(), [], kind)
                .unwrap();
        let mut code = shader_code::Image::prepare(arena, &mut code_ram, 0x60a00002).unwrap();
        let mut image = Image::prepare(claim(), &mut ram, 0x123456789abcdef).unwrap();
        let result = shader::run(
            &mut bus,
            &mut clock,
            &mut image,
            &mut code,
            13_000_000,
            &mut ShaderCompletion,
        );
        assert_eq!(result.baseline.code(), 0x30f);
        assert_eq!(
            result.passed(),
            defect == 0,
            "defect {defect}: {:?}, code {:?}",
            result.fragment,
            result.code_unchanged
        );
        if defect == 0 {
            assert_eq!(bus.writes.iter().filter(|w| w.0 == 0x18e0).count(), 2);
            assert!(bus.writes.contains(&(0x2410, 0x100013)));
            assert_eq!(result.heap_cursors, Some([0x106100, 0x185f00]));
            let memory = ram.0.borrow();
            for page in 0..512 {
                let leaf = memory[4 * 512 + page];
                assert_eq!(leaf & 3 == 1, (256..390).contains(&page), "leaf {page}");
            }
            let off = bus.writes.iter().position(|&w| w == (0x1d0, 1)).unwrap();
            assert!(bus.writes[off + 1..].contains(&(0x2400, 0)));
            assert!(result.fragment.unwrap().safe_to_close());
        }
        if matches!(defect, 12 | 13 | 17) {
            assert!(!result.fragment.unwrap().safe_to_close());
        }
        if defect != 0 {
            assert_eq!(result.heap_cursors, None);
        }
    }
}

#[test]
fn every_raster_mmio_write_failure_preserves_retirement_and_prevents_success() {
    fn trial(fail: usize, after: bool) -> (shader::Result, Bus) {
        let (mut ram, mut bus, mut clock) = fixture();
        bus.raster_scope = true;
        bus.fail = fail;
        bus.after = after;
        let kind = shader_code::Kind::Raster;
        let words = Rc::new(RefCell::new(vec![0; kind.bytes() / 8]));
        bus.shader_code = Some(words.clone());
        let mut code_ram = CodeRam(words);
        let arena =
            shader_code::Arena::claim_kind(Region::new(0x40080000, 0xc800000).unwrap(), [], kind)
                .unwrap();
        let mut code = shader_code::Image::prepare(arena, &mut code_ram, 0x60a00002).unwrap();
        let mut image = Image::prepare(claim(), &mut ram, 0x123456789abcdef).unwrap();
        let result = shader::run(
            &mut bus,
            &mut clock,
            &mut image,
            &mut code,
            13_000_000,
            &mut ShaderCompletion,
        );
        (result, bus)
    }
    let (golden, bus) = trial(0, false);
    assert!(golden.passed());
    for fail in 1..=bus.writes.len() {
        for after in [false, true] {
            let (result, broken) = trial(fail, after);
            assert!(!result.passed(), "write {fail}, after={after}");
            if result.baseline.code() != 0x30f {
                assert!(result.fragment.is_none());
                assert!(!broken.writes.contains(&(0x190, 1)));
            }
            if result.fragment.is_some_and(|r| !r.safe_to_close()) {
                assert_eq!(result.code_unchanged, None);
                // No new root/code publication after an uncertain live job.
                let tail = &broken.writes[fail..];
                assert!(!tail.contains(&(0x2400, 0x48011007)));
            }
        }
    }
}

#[test]
fn native_vertex_jobs_verify_instances_all_outputs_immutable_inputs_and_retirement() {
    for defect in 0..=10 {
        let (mut ram, mut bus, mut clock) = fixture();
        bus.vertex_scope = true;
        bus.vertex_defect = defect;
        if defect == 10 {
            bus.regs.insert(0xc4, 0x20e);
        }
        let kind = shader_code::Kind::Vertex;
        let words = Rc::new(RefCell::new(vec![0; kind.bytes() / 8]));
        bus.shader_code = Some(words.clone());
        let mut code_ram = CodeRam(words);
        let arena =
            shader_code::Arena::claim_kind(Region::new(0x40080000, 0xc800000).unwrap(), [], kind)
                .unwrap();
        let mut code = shader_code::Image::prepare(arena, &mut code_ram, 0x60a00002).unwrap();
        let mut image = Image::prepare(claim(), &mut ram, 0x0123456789abcdef).unwrap();
        let result = shader::run(
            &mut bus,
            &mut clock,
            &mut image,
            &mut code,
            13_000_000,
            &mut ShaderCompletion,
        );
        assert_eq!(result.baseline.code(), 0x30f);
        assert_eq!(
            result.passed(),
            defect == 0,
            "defect {defect}: {:?}",
            result.fragment
        );
        if defect == 0 {
            assert_eq!(bus.writes.iter().filter(|w| w.0 == 0x18e0).count(), 2);
            assert_eq!(result.code_unchanged, Some(true));
        }
        if defect == 10 {
            assert!(!bus.writes.iter().any(|w| w.0 == 0x18e0));
        }
        if matches!(defect, 7 | 8) {
            assert!(!result.fragment.unwrap().safe_to_close());
        }
    }
}
#[test]
fn trusted_fragment_validates_descriptors_pixels_code_and_all_guards() {
    shader_cases(shader_code::Kind::Flat);
}
#[test]
fn sampled_fragment_validates_varyings_textures_uniforms_and_readonly_resources() {
    shader_cases(shader_code::Kind::Sampled);
}
#[test]
fn system_effects_validate_clipping_opacity_filter_and_readonly_resources() {
    shader_cases(shader_code::Kind::Effects);
}
#[test]
fn system_materials_validate_rounding_gradient_refraction_and_all_guard_ranges() {
    shader_cases(shader_code::Kind::Materials);
}
fn shader_cases(kind: shader_code::Kind) {
    for defect in 0..if matches!(
        kind,
        shader_code::Kind::Effects | shader_code::Kind::Materials
    ) {
        14
    } else if kind == shader_code::Kind::Sampled {
        11
    } else {
        8
    } {
        let (mut ram, mut bus, mut clock) = fixture();
        let words = Rc::new(RefCell::new(vec![0; kind.bytes() / 8]));
        let mut code_ram = CodeRam(words.clone());
        bus.shader_code = Some(words.clone());
        let claim_code =
            shader_code::Arena::claim_kind(Region::new(0x40080000, 0xc800000).unwrap(), [], kind)
                .unwrap();
        let mut code = shader_code::Image::prepare(claim_code, &mut code_ram, 0x60a00002).unwrap();
        let mut image = Image::prepare(claim(), &mut ram, 0x0123456789abcdef).unwrap();
        match defect {
            1 => bus.shader_skip = true,
            2 => bus.shader_code_corrupt = true,
            3 if kind == shader_code::Kind::Materials => bus.sampled_defect = 6,
            3 => bus.clear_wrong_pixel = true,
            4 => bus.clear_corrupt_row_padding = true,
            5 => bus.clear_fault = true,
            6 => words.borrow_mut()[512] ^= 1,
            7 => bus.clear_skip_last_tile = true,
            8..=13 => bus.sampled_defect = defect - 7,
            _ => (),
        }
        let result = shader::run(
            &mut bus,
            &mut clock,
            &mut image,
            &mut code,
            13_000_000,
            &mut ShaderCompletion,
        );
        assert_eq!(result.passed(), defect == 0, "defect {defect}");
        assert_eq!(result.baseline.code(), 0x30f);
        if defect == 0 {
            assert_eq!(result.fragment.unwrap().code(), 0x30f);
            assert_eq!(result.code_unchanged, Some(true));
        } else if matches!(defect, 2 | 10) {
            assert_eq!(result.code_unchanged, Some(false));
        } else if matches!(defect, 5 | 6) {
            assert_eq!(result.code_unchanged, None);
        }
    }
}
#[test]
fn shader_code_claim_and_revision_are_checked_before_publication() {
    let owner = Region::new(shader_code::BASE, shader_code::BYTES as u64).unwrap();
    assert!(shader_code::Arena::claim(owner, [owner]).is_err());
    assert!(shader_code::Arena::claim_kind(owner, [], shader_code::Kind::Sampled).is_err());
    let full = Region::new(shader_code::BASE, shader_code::SAMPLED_BYTES as u64).unwrap();
    let last_page = Region::new(shader_code::BASE + 12288, 4096).unwrap();
    assert!(shader_code::Arena::claim_kind(full, [last_page], shader_code::Kind::Sampled).is_err());
    assert!(
        shader_code::Arena::claim(
            Region::new(shader_code::BASE + 1, shader_code::BYTES as u64).unwrap(),
            []
        )
        .is_err()
    );
    for id in [0x08600002, 0x60a00003, 0x60a00002] {
        let data = Rc::new(RefCell::new(vec![0; shader_code::WORDS]));
        let mut ram = CodeRam(data.clone());
        let claim = shader_code::Arena::claim(owner, []).unwrap();
        assert_eq!(
            shader_code::Image::prepare(claim, &mut ram, id).is_ok(),
            id == 0x60a00002
        );
        if id != 0x60a00002 {
            assert!(data.borrow().iter().all(|v| *v == 0));
        }
    }
}

#[test]
fn raster_workspace_claim_includes_entire_heap_and_unmapped_guards() {
    let kind = shader_code::Kind::Raster;
    assert_eq!(kind.bytes(), 557056);
    let end = shader_code::BASE + kind.bytes() as u64;
    let owner = Region::new(shader_code::BASE, kind.bytes() as u64).unwrap();
    assert!(shader_code::Arena::claim_kind(owner, [], kind).is_ok());
    // An older 48 KiB reservation, or even one missing just the final guard
    // page, cannot publish the enlarged heap.
    for bytes in [49152, kind.bytes() - 4096] {
        let short = Region::new(shader_code::BASE, bytes as u64).unwrap();
        assert!(shader_code::Arena::claim_kind(short, [], kind).is_err());
    }
    for offset in [24576, 131 * 4096, 134 * 4096, 135 * 4096] {
        let occupied = Region::new(shader_code::BASE + offset, 4096).unwrap();
        assert!(shader_code::Arena::claim_kind(owner, [occupied], kind).is_err());
    }
    let adjacent = Region::new(end, 4096).unwrap();
    assert!(shader_code::Arena::claim_kind(owner, [adjacent], kind).is_ok());
}

struct ScanRam {
    base: u64,
    data: Words,
}
impl Memory for ScanRam {
    fn base(&self) -> u64 {
        self.base
    }
    fn words(&self) -> usize {
        self.data.borrow().len()
    }
    fn read(&mut self, i: usize) -> Result<u64, RamError> {
        self.data.borrow().get(i).copied().ok_or(RamError::Bounds)
    }
    fn write(&mut self, i: usize, v: u64) -> Result<(), RamError> {
        *self.data.borrow_mut().get_mut(i).ok_or(RamError::Bounds)? = v;
        Ok(())
    }
    fn publish(&mut self) {}
}
fn scan_claim() -> ogen_t40_port::gpu::scanout_image::Arena {
    use ogen_t40_port::gpu::scanout_image::Arena;
    Arena::claim(
        Region::new(0x40080000, 0xc800000).unwrap(),
        [
            Region::new(dma_image::BASE, dma_image::BYTES as u64).unwrap(),
            Region::new(0x48020000, 0x88000).unwrap(),
        ],
        Region::new(0x7f140000, 0xdb0000).unwrap(),
    )
    .unwrap()
}
fn scan_fixture() -> (ScanRam, ScanRam) {
    use ogen_t40_port::gpu::scanout_image as s;
    (
        ScanRam {
            base: s::BASE,
            data: Rc::new(RefCell::new(vec![0; s::WORDS])),
        },
        ScanRam {
            base: s::PIXEL_BASE,
            data: Rc::new(RefCell::new(vec![0; s::PIXEL_WORDS])),
        },
    )
}
fn scan_batch(
    ram: &mut Ram,
    bus: &mut Bus,
    clock: &mut Clock,
    tables: &mut ScanRam,
    pixels: &mut ScanRam,
) -> ogen_t40_port::gpu::scanout::ReportSet {
    use ogen_t40_port::gpu::{scanout, scanout_image};
    bus.scanout_tables = Some(tables.data.clone());
    bus.scanout_pixels = Some(pixels.data.clone());
    let mut output = scanout_image::Image::prepare(
        scan_claim(),
        display_model::topology(None, None).unwrap(),
        tables,
        pixels,
    )
    .unwrap();
    let mut image = Image::prepare(claim(), ram, 0x0123456789abcdef).unwrap();
    scanout::run(bus, clock, &mut image, &mut output, 13_000_000)
}
#[test]
fn scanout_direct_pixels_and_every_page_have_the_closed_physical_mapping() {
    use ogen_t40_port::gpu::scanout_image as s;
    let (mut ram, mut bus, mut clock) = fixture();
    let (mut tables, mut pixels) = scan_fixture();
    let r = scan_batch(&mut ram, &mut bus, &mut clock, &mut tables, &mut pixels);
    assert_eq!(r.memory.code(), 0x30f);
    assert_eq!(r.clear.unwrap().code(), 0x30f);
    let r = r.scanout.unwrap();
    assert_eq!(r.code(), 0x30f);
    assert_eq!(bus.scanout_jobs, 3);
    assert_eq!(r.result, [0xff36b2d9ff36b2d9, 0xffdb5e37ffdb5e37]);
    assert!(bus.writes.contains(&(0x2410, 22)));
    assert_eq!(bus.reg(0x2400), 0);
    assert_eq!(bus.reg(0x160), 0);
    for page in 0..2048 {
        let va = page * 4096;
        let expected = if va == 0x100000 {
            Some(0x48015000)
        } else if va == 0x102000 {
            Some(0x48016000)
        } else if (0x400000..0x7e8000).contains(&va) {
            Some(0x7f910000 + va - 0x400000)
        } else {
            None
        };
        assert_eq!(
            scanout_model::physical(&ram.0.borrow(), &tables.data.borrow(), va),
            expected,
            "VA {va:x}"
        );
    }
    assert_eq!(s::BYTES, 16384);
    assert_eq!(s::PAGES, 1000);
    assert!(s::BASE + s::BYTES as u64 <= shader_code::BASE);
    for (i, word) in pixels.data.borrow().iter().enumerate() {
        assert_eq!(
            *word,
            if i < s::PIXEL_WORDS / 2 {
                0xff36b2d9ff36b2d9
            } else {
                0xffdb5e37ffdb5e37
            }
        );
    }
}
#[test]
fn scanout_partial_pixels_format_tables_headers_and_extra_leaves_fail_closed() {
    for defect in 1..=9 {
        let (mut ram, mut bus, mut clock) = fixture();
        let (mut tables, mut pixels) = scan_fixture();
        bus.scanout_defect = defect;
        let r = scan_batch(&mut ram, &mut bus, &mut clock, &mut tables, &mut pixels);
        assert_eq!(r.memory.code(), 0x30f);
        assert_eq!(r.clear.unwrap().code(), 0x30f);
        let r = r.scanout.unwrap();
        assert_ne!(r.code(), 0x30f, "defect {defect}");
        assert!(!r.verified);
        assert_eq!(r.error, Some(Error::Memory));
        assert!(r.safe_to_close());
        assert!(r.mismatch.is_some());
    }
}
#[test]
fn scanout_baseline_failure_never_links_external_pages_or_starts_output_jobs() {
    for defect in 0..3 {
        let (mut ram, mut bus, mut clock) = fixture();
        let (mut tables, mut pixels) = scan_fixture();
        match defect {
            0 => bus.stalled = true,
            1 => bus.no_flush = true,
            _ => bus.clear_wrong_pixel = true,
        }
        let r = scan_batch(&mut ram, &mut bus, &mut clock, &mut tables, &mut pixels);
        assert!(r.scanout.is_none());
        assert_eq!(bus.scanout_jobs, 0);
        assert_eq!(ram.0.borrow()[3 * 512 + 2], 2);
        assert_eq!(ram.0.borrow()[3 * 512 + 3], 2);
    }
}
#[test]
fn scanout_uncertain_dma_keeps_mapping_and_never_claims_pixel_retirement() {
    let (mut ram, mut bus, mut clock) = fixture();
    let (mut tables, mut pixels) = scan_fixture();
    bus.scanout_defect = 10;
    let r = scan_batch(&mut ram, &mut bus, &mut clock, &mut tables, &mut pixels)
        .scanout
        .unwrap();
    assert!(!r.safe_to_close());
    assert!(!r.verified);
    assert!(!r.retired);
    assert_eq!(bus.reg(0x2400), 0x48011007);
    assert!(r.mismatch.is_none()); // No inspection of potentially live GPU output.
}
#[test]
fn scanout_every_write_interruption_preserves_failure_and_blocks_reuse() {
    let (mut ram, mut bus, mut clock) = fixture();
    let (mut tables, mut pixels) = scan_fixture();
    assert_eq!(
        scan_batch(&mut ram, &mut bus, &mut clock, &mut tables, &mut pixels)
            .scanout
            .unwrap()
            .code(),
        0x30f
    );
    let first = bus
        .writes
        .iter()
        .enumerate()
        .filter(|(_, w)| **w == (0x1a0, 1))
        .nth(2)
        .unwrap()
        .0
        + 1;
    let count = bus.writes.len();
    for after in [false, true] {
        for fail in first..=count {
            let (mut ram, mut bus, mut clock) = fixture();
            let (mut tables, mut pixels) = scan_fixture();
            bus.fail = fail;
            bus.after = after;
            let r = scan_batch(&mut ram, &mut bus, &mut clock, &mut tables, &mut pixels)
                .scanout
                .unwrap();
            assert_ne!(r.code(), 0x30f, "write {fail}, after {after}");
            if !r.safe_to_close() {
                assert!(!r.verified);
            }
        }
    }
}
#[test]
fn scanout_foreign_reservations_or_memory_views_are_rejected_before_use() {
    use ogen_t40_port::gpu::scanout_image as s;
    let owner = Region::new(0x40080000, 0xc800000).unwrap();
    let frame = Region::new(0x7f140000, 0xdb0000).unwrap();
    assert!(s::Arena::claim(Region::new(s::BASE, 8192).unwrap(), [], frame).is_err());
    for at in [s::BASE, s::BASE + s::BYTES as u64 - 1] {
        assert!(s::Arena::claim(owner, [Region::new(at, 1).unwrap()], frame).is_err());
    }
    for frame in [
        Region::new(0x7f140000, 800 * 1280 * 4 * 2).unwrap(),
        Region::new(0x7f910000, 4096000).unwrap(),
    ] {
        assert!(s::Arena::claim(owner, [], frame).is_err());
    }
    for defect in 0..4 {
        let (mut tables, mut pixels) = scan_fixture();
        match defect {
            0 => tables.base += 4096,
            1 => {
                tables.data.borrow_mut().pop();
            }
            2 => pixels.base -= 4096,
            _ => {
                pixels.data.borrow_mut().pop();
            }
        }
        assert!(
            s::Image::prepare(
                scan_claim(),
                display_model::topology(None, None).unwrap(),
                &mut tables,
                &mut pixels
            )
            .is_err()
        );
        assert!(pixels.data.borrow().iter().all(|v| *v == 0));
    }
}

#[test]
fn persistent_gpu_session_keeps_one_as_and_redraws_distinct_owned_outputs() {
    use gen_graphics::submission::{FrameEvent, FrameQueue, ScanoutEvent};
    use ogen_t40_port::gpu::{live, scanout, scanout_image, stream_image as s};
    let mut ram = Ram(Rc::new(RefCell::new(vec![0; dma_image::WORDS])));
    let mut bus = Bus::new(ram.0.clone());
    let mut clock = Clock {
        ticks: 0,
        frozen: false,
    };
    let (mut old_tables, mut old_pixels) = scan_fixture();
    bus.scanout_tables = Some(old_tables.data.clone());
    bus.scanout_pixels = Some(old_pixels.data.clone());
    let mut image = Image::prepare(claim(), &mut ram, 17).unwrap();
    let mut old = scanout_image::Image::prepare(
        scan_claim(),
        display_model::topology(None, None).unwrap(),
        &mut old_tables,
        &mut old_pixels,
    )
    .unwrap();
    assert_eq!(
        scanout::run(&mut bus, &mut clock, &mut image, &mut old, 13_000_000)
            .scanout
            .unwrap()
            .code(),
        0x30f
    );
    let mut tables = ScanRam {
        base: s::BASE,
        data: Rc::new(RefCell::new(vec![0; s::WORDS])),
    };
    let mut pixels = ScanRam {
        base: s::PIXEL_BASE,
        data: Rc::new(RefCell::new(vec![0; s::PIXEL_WORDS])),
    };
    let claim = s::Arena::claim(
        Region::new(0x40080000, 0xc800000).unwrap(),
        [],
        Region::new(0x7f140000, 0xdb0000).unwrap(),
    )
    .unwrap();
    bus.scanout_tables = Some(tables.data.clone());
    let mut tables_owner = s::Tables::prepare(claim, &mut tables).unwrap();
    bus.scanout_pixels = Some(pixels.data.clone());
    let mut queue = FrameQueue::new(5);
    let start = bus.writes.len();
    let command_words = bus.ram.clone();
    let mut session = live::Session::new(&mut bus, &mut clock, &mut image, 5);
    session.open(13_000_000).unwrap();
    assert_eq!(session.open(13_000_000), Err(Error::Precondition));
    let mut front = 4; // public boot cover occupies output 2
    let mut seen = 0;
    for index in 0..12 {
        let lease = queue
            .reserve_in(u64::from(index >= 6), 1 << (index % 3))
            .unwrap();
        assert_eq!((1 << lease.output) & front, 0);
        assert!(session.available());
        // Reject before any command arena mutation, while the AS stays live.
        let unchanged = command_words.borrow().clone();
        for (bad, mask) in [
            (
                gen_graphics::submission::FrameLease { output: 3, ..lease },
                7,
            ),
            (lease, 0),
            (lease, 8),
            (lease, front),
            (
                gen_graphics::submission::FrameLease {
                    token: gen_graphics::FrameToken {
                        generation: 6,
                        ..lease.token
                    },
                    ..lease
                },
                7,
            ),
            (
                gen_graphics::submission::FrameLease {
                    token: gen_graphics::FrameToken {
                        epoch: 2,
                        ..lease.token
                    },
                    ..lease
                },
                7,
            ),
        ] {
            assert_eq!(session.begin(bad, mask), Err(Error::Precondition));
            assert!(session.available());
        }
        assert_eq!(*command_words.borrow(), unchanged);
        session.begin(lease, 7 & !front).unwrap();
        assert_eq!(session.begin(lease, 7), Err(Error::Precondition));
        queue.publish(lease).unwrap();
        assert!(!session.available());
        assert!(session.take_published().is_none());
        let mut done = false;
        for _ in 0..100 {
            let now = session.now();
            if session.poll_public(now).unwrap() {
                done = true;
                break;
            }
        }
        assert!(done);
        let published = session.take_published().unwrap();
        assert_eq!(published.lease(), lease);
        assert!(session.take_published().is_none());
        session.verify_commands().unwrap();
        assert!(tables_owner.inspect().unwrap().is_none());
        assert!(
            s::inspect_pixels(&mut pixels, lease.output, lease.token.sequence, true)
                .unwrap()
                .is_none()
        );
        queue
            .event(FrameEvent {
                token: lease.token,
                rendered: true,
                scanout: ScanoutEvent::None,
            })
            .unwrap();
        assert_eq!(queue.completed(), None);
        queue
            .event(FrameEvent {
                token: lease.token,
                rendered: false,
                scanout: ScanoutEvent::Accepted,
            })
            .unwrap();
        assert_eq!(queue.completed(), Some(lease.token));
        seen |= 1 << lease.output;
        front = 1 << lease.output;
        if index == 5 {
            queue.invalidate(1).unwrap();
            session.invalidate(1).unwrap();
            front = 0; // independent display stop, not GPU completion
        }
    }
    assert_eq!(seen, 7);
    // No idle bus access, and monotonic time spans frames rather than being
    // reset by replacing the per-frame owner.
    assert_eq!(session.poll_public(0), Ok(false));
    let lease = queue.reserve_in(1, 1).unwrap();
    session.begin(lease, 1).unwrap();
    assert_eq!(session.poll_public(0), Err(Error::Clock));
    assert!(!session.available());
    assert!(session.take_published().is_none());
    session.close().unwrap();
    assert!(session.safe_to_close());
    let writes = &bus.writes[start..];
    assert_eq!(
        writes
            .iter()
            .filter(|&&(r, v)| r == 0x2400 && v != 0)
            .count(),
        1
    );
    assert_eq!(
        writes
            .iter()
            .filter(|&&(r, v)| r == 0x2400 && v == 0)
            .count(),
        1
    );
    assert_eq!(writes.iter().filter(|&&(r, _)| r == 0x180).count(), 1);
    assert_eq!(writes.iter().filter(|&&(r, _)| r == 0x1860).count(), 36);
}
