use gen_cypher::{GenCypher, SymmetricOptions};

fn sequence(start: u8, length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| start.wrapping_add(index.to_le_bytes()[0]))
        .collect()
}

fn create_configured(inputs: &[Vec<u8>; 6]) -> GenCypher {
    GenCypher::new(
        &inputs[0],
        &[&inputs[1], &inputs[2]],
        SymmetricOptions {
            salt: Some(&inputs[3]),
            pepper: Some(&inputs[4]),
            aad_static: Some(&inputs[5]),
        },
    )
    .unwrap()
}

fn inputs() -> [Vec<u8>; 6] {
    [
        sequence(1, 64),
        sequence(81, 32),
        sequence(121, 64),
        sequence(191, 32),
        sequence(11, 17),
        sequence(41, 19),
    ]
}

#[test]
fn caller_mutation_and_sibling_destruction_leave_cipher_material_intact() {
    let mut material = inputs();
    let originals = material.clone();
    let cipher = create_configured(&material);
    let sibling = create_configured(&material);
    let peer = create_configured(&originals);
    assert_eq!(material, originals);

    for value in &mut material {
        value.fill(0);
    }
    let plaintext = b"caller-owned key material";
    let aad = Some(b"key-ownership-regression".as_slice());
    let envelope = cipher.encode(plaintext, aad).unwrap();
    assert_eq!(peer.decode(&envelope, aad).unwrap(), plaintext);
    let peer_envelope = peer.encode(plaintext, aad).unwrap();
    assert_eq!(cipher.decode(&peer_envelope, aad).unwrap(), plaintext);

    for value in &mut material {
        value.fill(0x5a);
    }
    cipher.destroy();
    assert!(material.iter().flatten().all(|byte| *byte == 0x5a));
    assert_eq!(sibling.decode(&envelope, aad).unwrap(), plaintext);
}

#[test]
fn destroying_a_cipher_preserves_caller_material() {
    let material = inputs();
    let originals = material.clone();
    let cipher = create_configured(&material);
    cipher.destroy();
    assert_eq!(material, originals);
}
