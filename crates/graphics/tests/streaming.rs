use gen_graphics::{GraphicsError as Error, virgl::Encoder};

#[test]
fn generated_commands_match_split_payload_encoding_exactly() {
    for length in [0, 1, 22, 256 * 22, 65_532] {
        let head = [42, 17, 9];
        let words: Vec<_> = (0..length as u32)
            .map(|n| n.wrapping_mul(981_391))
            .collect();
        let mut old = vec![0xdeadbeef; length + head.len() + 1];
        let mut new = old.clone();
        let mut reference = Encoder::new(&mut old);
        let mut streamed = Encoder::new(&mut new);
        reference.command_parts(9, 3, &head, &words).unwrap();
        streamed
            .command_generated(9, 3, &head, length, |out| {
                for chunk in words.chunks(22) {
                    out.extend(chunk)?;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(streamed.words(), reference.words());
    }
}

#[test]
fn partial_failed_and_overflowed_payloads_never_publish_stale_words() {
    let mut storage = [0xdeadbeef; 32];
    let mut encoder = Encoder::new(&mut storage);
    encoder.command(7, 2, &[1, 2]).unwrap();
    let prefix = encoder.words().to_vec();
    assert_eq!(
        encoder.command_generated(9, 0, &[10], 8, |out| out.extend(&[11, 12])),
        Err(Error::Invalid)
    );
    assert_eq!(encoder.words(), prefix);
    assert_eq!(
        encoder.command_generated(9, 0, &[10], 8, |out| {
            out.extend(&[11, 12])?;
            Err(Error::Invalid)
        }),
        Err(Error::Invalid)
    );
    assert_eq!(encoder.words(), prefix);
    assert_eq!(
        encoder.command_generated(9, 0, &[10], 1, |out| out.extend(&[11, 12])),
        Err(Error::Capacity)
    );
    assert_eq!(encoder.words(), prefix);
    for size in [32, 65_536, usize::MAX] {
        assert_eq!(
            encoder.command_generated(9, 0, &[], size, |_| panic!("capacity checked first")),
            Err(Error::Capacity)
        );
        assert_eq!(encoder.words(), prefix);
    }
    encoder
        .command_generated(9, 0, &[8], 2, |out| out.extend(&[9, 10]))
        .unwrap();
    assert_eq!(&encoder.words()[prefix.len()..], &[0x0003_0009, 8, 9, 10]);
}
