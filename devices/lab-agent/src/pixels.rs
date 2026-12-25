//! Bounded comparison of public synthetic pixel samples, not frame counters.
//! No transport, addresses or private pixels. A match is only as representative
//! as the adapter's sample set; it does not attest panel stability or all pixels.
pub const MAX_SAMPLES: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Difference {
    pub samples: u16,
    pub mismatches: u16,
    pub maximum_channel_error: u8,
    pub first_mismatch: Option<u16>,
}

/// RGB only: presentation alpha is unspecified. The supplied tolerance is
/// explicit in the evidence; callers must not raise it to hide a failure.
pub fn compare(expected: &[u32], actual: &[u32], tolerance: u8) -> Option<Difference> {
    if expected.is_empty() || expected.len() > MAX_SAMPLES || actual.len() != expected.len() {
        return None;
    }
    let mut result = Difference {
        samples: expected.len() as u16,
        ..Difference::default()
    };
    for (i, (&a, &b)) in expected.iter().zip(actual).enumerate() {
        let error = [0, 8, 16]
            .map(|shift| ((a >> shift) as u8).abs_diff((b >> shift) as u8))
            .into_iter()
            .max()
            .unwrap_or(0);
        result.maximum_channel_error = result.maximum_channel_error.max(error);
        if error > tolerance {
            result.mismatches += 1;
            result.first_mismatch.get_or_insert(i as u16);
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_stale_and_reordered_content_fail_even_when_frame_counts_match() {
        let reference = [0xfffefdfc, 0xff123456, 0xffa0b0c0, 0xff000000];
        assert_eq!(
            compare(&reference, &reference.map(|p| p & 0xffffff), 0)
                .unwrap()
                .mismatches,
            0
        );
        for actual in [
            [0; 4],
            [reference[0]; 4],
            [reference[1], reference[0], reference[3], reference[2]],
        ] {
            let diff = compare(&reference, &actual, 1).unwrap();
            assert!(diff.mismatches > 0 && diff.maximum_channel_error > 1);
            assert!(diff.first_mismatch.is_some());
        }
        assert_eq!(compare(&[0x123456], &[0x123557], 1).unwrap().mismatches, 0);
        assert_eq!(compare(&[0x123456], &[0x123658], 1).unwrap().mismatches, 1);
        assert_eq!(compare(&[], &[], 0), None);
        assert_eq!(compare(&[0; 513], &[0; 513], 0), None);
        assert_eq!(compare(&[0; 2], &[0], 0), None);
    }
}
