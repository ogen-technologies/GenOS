use ogen_t40_port::scanout::{
    observation, path,
    update::{BASE, Error, FRAME_BYTES, Topology},
};

struct Snapshot {
    words: Vec<u32>,
    cursor: usize,
}
impl observation::Registers for Snapshot {
    fn read(&mut self, _: observation::Register) -> Result<u32, observation::Error> {
        let v = self.words[self.cursor % 27];
        self.cursor += 1;
        Ok(v)
    }
}
impl path::Registers for Snapshot {
    fn read(&mut self, _: path::Register) -> Result<u32, observation::Error> {
        let v = self.words[self.cursor % 38];
        self.cursor += 1;
        Ok(v)
    }
}
pub fn topology(change_ovl: Option<usize>, change_path: Option<usize>) -> Result<Topology, Error> {
    let mut o = vec![0; 27];
    for (n, value) in [
        (2, 1),
        (3, 0x05000320),
        (4, 0x01000001),
        (5, 9),
        (7, 0x21ff),
        (8, 0x05000320),
        (10, 0x21ff0c80),
        (11, BASE),
        (22, 0x21ff),
        (23, 0x05000320),
        (25, 0x21ff0c80),
        (26, BASE + FRAME_BYTES),
    ] {
        o[n] = value;
    }
    let mut p = vec![0; 38];
    for (n, value) in [
        (0, 2),
        (1, 2),
        (4, 0x101),
        (5, 800),
        (6, 1280),
        (10, 1),
        (14, 3),
        (17, 1),
        (18, 1),
        (21, 0x41),
        (22, 0xfe601),
    ] {
        p[n] = value;
    }
    if let Some(n) = change_ovl {
        o[n] ^= 1;
    }
    if let Some(n) = change_path {
        p[n] ^= 1;
    }
    let ovl = observation::Observation::capture(&mut Snapshot {
        words: o,
        cursor: 0,
    })
    .unwrap();
    let path = path::Observation::capture(&mut Snapshot {
        words: p,
        cursor: 0,
    })
    .unwrap();
    Topology::validate(&ovl, &path)
}
