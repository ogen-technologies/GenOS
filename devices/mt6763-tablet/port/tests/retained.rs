use ogen_t40_port::retained::{CAPACITY, HEADER_WORDS, SIGNATURE, TAG, progress, progress_word};

fn header() -> [u32; HEADER_WORDS] {
    [
        SIGNATURE, 64, 128, 64, 192, 256, 64, 0, 0, 0, CAPACITY, 320, 1664, 0, 0, 384,
    ]
}

#[test]
fn progress_word_belongs_only_to_the_existing_kernel_diagnostic_section() {
    let words = header();
    assert_eq!(progress_word(&words).unwrap(), 320 / 4);
    for level in [1, 2] {
        for stage in [0, 0x10, 0x20, 0x40, 0xe1, 255] {
            let value = progress(stage, level).unwrap();
            assert_eq!(value & 0xffff0000, TAG);
            assert_eq!((value >> 4) & 255, stage as u32);
            assert_eq!(value & 15, level as u32);
        }
    }
    for level in [0, 3, 255] {
        assert!(progress(0x10, level).is_err());
    }
}

#[test]
fn unknown_layout_overflow_alignment_and_overlap_never_produce_a_write_address() {
    for field in [0, 1, 2, 3, 4, 5, 6, 10, 11, 12] {
        for value in [0, 1, u32::MAX, CAPACITY + 64] {
            let mut words = header();
            words[field] = value;
            // A one-byte PL structure still occupies the same 64-byte slot.
            if field == 3 && value == 1 {
                assert_eq!(progress_word(&words).unwrap(), 80);
            } else {
                assert!(
                    progress_word(&words).is_err(),
                    "field={field} value={value}"
                );
            }
        }
    }
    for kernel in [4, 64, 128, 192, 256, 321, CAPACITY - 4] {
        let mut words = header();
        words[11] = kernel;
        assert!(progress_word(&words).is_err());
    }
}
