//! Host memory/geometry model, not an emulator of native Mali instructions.
//! Walks the actual leaf table and consumes encoded attributes and varyings.
struct Memory<'a> {
    dma: &'a mut [u64],
    code: &'a mut [u64],
}
impl Memory<'_> {
    fn location(&self, va: u64, write: bool) -> (bool, usize) {
        assert!((0x100000..0x186000).contains(&va));
        let leaf = self.dma[4 * 512 + (va as usize >> 12) % 512];
        assert_eq!(leaf & 3, 1);
        assert_ne!(leaf & 64, 0);
        if write {
            assert_ne!(leaf & 128, 0);
        }
        let pa = (leaf & 0x000000fffffff000) | (va & 4095);
        if (0x48010000..0x48018000).contains(&pa) {
            (false, ((pa - 0x48010000) / 8) as usize)
        } else {
            assert!((0x48020000..0x480a8000).contains(&pa));
            (true, ((pa - 0x48020000) / 8) as usize)
        }
    }
    fn read(&self, va: u64) -> u64 {
        let (code, i) = self.location(va, false);
        if code { self.code[i] } else { self.dma[i] }
    }
    fn write(&mut self, va: u64, value: u64) {
        let (code, i) = self.location(va, true);
        if code {
            self.code[i] = value;
        } else {
            self.dma[i] = value;
        }
    }
    fn u32(&self, va: u64) -> u32 {
        (self.read(va) >> ((va & 4) * 8)) as u32
    }
    fn float(&self, va: u64) -> f32 {
        f32::from_bits(self.u32(va))
    }
    fn store32(&mut self, va: u64, value: u32) {
        let shift = (va & 4) * 8;
        self.write(
            va,
            (self.read(va) & !(0xffffffff << shift)) | (u64::from(value) << shift),
        );
    }
    fn vertex(&mut self, head: u64, defect: u8) {
        assert_eq!((self.read(head + 16) >> 1) & 127, 5);
        let draw = head + 64;
        let n = (self.read(head + 32) as u32) + 1;
        assert_eq!(n, 4);
        let attrs = self.read(draw + 72);
        let buffers = self.read(draw + 64);
        let va = self.read(draw + 88);
        let vb = self.read(draw + 80);
        let uniforms = self.read(draw + 24);
        let app = (self.read(uniforms) >> 12) * 16;
        let sys = (self.read(uniforms + 8) >> 12) * 16;
        for v in 0..n {
            let mut input = [[0f32; 4]; 8];
            for (i, row) in input.iter_mut().enumerate() {
                let a = self.read(attrs + i as u64 * 8);
                let b = buffers + (a & 511) * 16;
                let ptr = self.read(b) & 0x00ffffffffffffc0;
                let stride = self.read(b + 8) as u32;
                let size = self.read(b + 8) >> 32;
                let offset = u64::from(v) * u64::from(stride) + (a >> 32);
                let format = (a >> 22) & 255;
                assert!(offset + if format == 0xbb { 4 } else { 16 } <= size);
                for (k, x) in row.iter_mut().enumerate() {
                    let at = ptr + offset + k as u64 * 4;
                    *x = match format {
                        0xbf => self.float(at),
                        0xdd => self.u32(at) as i32 as f32,
                        0xbb => (self.u32(ptr + offset) >> (k * 8) & 255) as f32 / 255.,
                        _ => panic!("unexpected format"),
                    };
                }
            }
            let mut out = [[0f32; 4]; 9];
            out[1..].copy_from_slice(&input);
            out[0] = [0., 0., 0.5, 1.];
            for k in 0..2 {
                let p = input[0][k] * input[1][k + 2] + input[1][k];
                out[0][k] = (p * self.float(app + k as u64 * 4) + if k == 0 { -1. } else { 1. })
                    * self.float(sys + k as u64 * 4)
                    + self.float(sys + 16 + k as u64 * 4);
            }
            assert_eq!(out[6][2], 0.); // this fixture exercises the real rectangle branch
            for (k, value) in out[8].iter_mut().enumerate() {
                *value *= self.float(app + 16 + (k as u64 % 2) * 4);
            }
            out[8][1] = 1. - out[8][1];
            out[8][3] = -out[8][3];
            if defect == 1 {
                continue;
            }
            if defect == 2 {
                out[0][0] += 1.;
            }
            for (i, row) in out.iter().enumerate() {
                let a = self.read(va + i as u64 * 8);
                let b = vb + (a & 511) * 16;
                let ptr = self.read(b) & 0x00ffffffffffffc0;
                let stride = self.read(b + 8) as u32;
                let offset = u64::from(v) * u64::from(stride) + (a >> 32);
                assert!(offset + 16 <= self.read(b + 8) >> 32);
                for (k, value) in row.iter().enumerate() {
                    self.store32(ptr + offset + k as u64 * 4, value.to_bits());
                }
            }
        }
    }
    fn tile(&mut self, head: u64, defect: u8) {
        assert_eq!((self.read(head + 16) >> 1) & 127, 7);
        assert_eq!(self.read(head + 40) & 255, 10);
        assert_eq!(self.read(head + 48) >> 32, 3);
        let context = self.read(head + 72);
        let heap = self.read(context + 24);
        let base = self.read(heap + 8);
        assert_eq!(self.read(context + 8) >> 32, 18 | (16 << 16));
        let position = self.read(head + 128 + 16);
        if defect == 1 {
            // Deliberately missing vertex writes must survive the model so the
            // real owner, rather than a host assertion, rejects stale output.
            assert_ne!(self.float(position + 12), 1.);
        } else {
            assert_eq!(self.float(position + 12), 1.);
        }
        // Model a small public polygon list; no expected pixels are copied.
        self.write(context, base);
        self.write(base, head + 128);
        self.write(heap + 16, base + 256);
        let end = self.read(heap + 24);
        // Exercise both ends of the explicitly mapped heap, including its
        // highest leaf. This model does not predict real Mali consumption.
        self.write(end - 8, head);
        self.write(heap + 24, end - 256);
        if defect == 3 {
            self.write(heap + 16, self.read(heap + 24) + 1);
        }
        if defect == 4 {
            self.code[5 * 512 + 40] ^= 1;
        }
        if defect == 14 {
            self.code[134 * 512] ^= 1; // first unmapped trailing guard
        }
        if defect == 15 {
            self.write(heap + 16, base - 1);
        }
        if defect == 16 {
            self.write(heap + 8, base + 4096); // immutable heap base
        }
    }
    fn fragment(&mut self, head: u64, defect: u8) {
        assert_eq!((self.read(head + 16) >> 1) & 127, 9);
        let fb = self.read(head + 40) & !63;
        let extent = self.read(fb + 32);
        let w = (extent & 65535) + 1;
        let h = ((extent >> 16) & 65535) + 1;
        let context = self.read(fb + 56);
        let draw = self.read(self.read(context));
        let positions = self.read(draw + 16);
        let p = [
            self.float(positions),
            self.float(positions + 4),
            self.float(positions + 16),
            self.float(positions + 36),
        ];
        let attrs = self.read(draw + 88);
        let buffers = self.read(draw + 80);
        let source = self.read(buffers) & 0x00ffffffffffffc0;
        let get = |i: u64, k: u64| self.float(source + (self.read(attrs + i * 8) >> 32) + k * 4);
        let clip = [get(6, 0), get(6, 1), get(6, 2), get(6, 3)];
        let rgba = [get(2, 0), get(2, 1), get(2, 2), get(2, 3)];
        let clear = self.read(fb + 176) as u32;
        let target = self.read(fb + 160);
        let stride = self.read(fb + 168);
        assert_eq!(self.read(self.read(draw + 56)), 0x103600);
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let covered = px >= p[0]
                    && px < p[2]
                    && py >= p[1]
                    && py < p[3]
                    && px >= clip[0]
                    && px < clip[2]
                    && py >= clip[1]
                    && py < clip[3];
                let mut pixel = clear;
                if covered && defect != 5 {
                    pixel = 0;
                    for (i, v) in rgba.iter().enumerate() {
                        pixel |= (v.mul_add(255., 0.).round_ties_even() as u32) << (i * 8);
                    }
                }
                self.store32(target + y * stride + x * 4, pixel);
            }
        }
        if defect == 6 {
            self.store32(target, clear ^ 1);
        }
        if defect == 7 {
            self.store32(target + w * 4, 0);
        }
        if defect == 8 {
            self.code[0] ^= 1;
        }
        if defect == 9 {
            self.code[1024] ^= 1;
        }
        if defect == 10 {
            self.code[4 * 512 + 100] ^= 1;
        }
        if defect == 11 {
            self.code[512] ^= 1;
        }
    }
}
pub fn execute(dma: &mut [u64], code: &mut [u64], head: u64, defect: u8) {
    let mut m = Memory { dma, code };
    match (m.read(head + 16) >> 1) & 127 {
        5 => m.vertex(head, defect),
        7 => m.tile(head, defect),
        9 => m.fragment(head, defect),
        _ => panic!("unexpected job"),
    }
    m.write(head, 1);
}
