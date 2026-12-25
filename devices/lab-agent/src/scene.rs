//! Reproducible public scene campaign. No device addresses, rendering or I/O.
//! A completed command submission is not a presented frame: the adapter must
//! acknowledge each case only after its backend's display acceptance proof.
pub const PROFILES: u8 = 3;
pub const VIEWS: u8 = 8;
pub const SAMPLES: u8 = 3;
pub const FRAMES: u8 = PROFILES * VIEWS * SAMPLES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Case {
    pub index: u8,
    pub profile: u8,
    pub view: u8,
    pub sample: u8,
    pub at_ms: u64,
}
impl Case {
    pub const fn new(index: u8) -> Option<Self> {
        if index >= FRAMES {
            return None;
        }
        let sample = index % SAMPLES;
        let view = (index / SAMPLES) % VIEWS;
        Some(Self {
            index,
            profile: index / (VIEWS * SAMPLES),
            view,
            sample,
            at_ms: 1000 + view as u64 * 1000 + [0, 80, 400][sample as usize],
        })
    }
    pub const fn new_profile(self) -> bool {
        self.view == 0 && self.sample == 0
    }
    pub const fn new_view(self) -> bool {
        self.sample == 0
    }
    pub const fn revoke(self) -> bool {
        self.view == VIEWS - 1 && self.sample == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_profiles_transitions_and_revocations_are_bounded_and_ordered() {
        let (mut resets, mut revocations) = (0, 0);
        for index in 0..FRAMES {
            let case = Case::new(index).unwrap();
            assert_eq!(case.index, index);
            assert!(case.profile < PROFILES && case.view < VIEWS && case.sample < SAMPLES);
            resets += u8::from(case.new_profile());
            revocations += u8::from(case.revoke());
            if case.sample > 0 {
                assert!(case.at_ms > Case::new(index - 1).unwrap().at_ms);
            }
        }
        assert_eq!((resets, revocations), (3, 3));
        assert_eq!(Case::new(FRAMES), None);
        assert_eq!(Case::new(u8::MAX), None);
    }
}
