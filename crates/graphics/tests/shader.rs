use gen_graphics::{
    GraphicsError as Error,
    shader::{ABI, Program, Stage, Target},
};

#[test]
fn bifrost_model_decoding_preserves_variant_and_revision_for_validation() {
    let measured = Target::from_mali_id(0x60a0_0002).unwrap();
    assert_eq!(
        measured,
        Target::MaliBifrost {
            product: 0x60a0,
            revision: 2
        }
    );
    let program = Program {
        abi: ABI,
        target: measured,
        stage: Stage::Fragment,
        code: &[1; 32],
        entry: 0,
        scratch_bytes: 0,
    };
    assert_eq!(program.validate(measured), Ok(()));
    for other in [0x6000_0002, 0x60a0_0001, 0x60b0_0002] {
        assert_eq!(
            program.validate(Target::from_mali_id(other).unwrap()),
            Err(Error::Unsupported)
        );
    }
    for unknown in [0x60a1_0002, 0x70a0_0002, 0x0960_2000] {
        assert_eq!(Target::from_mali_id(unknown), Err(Error::Unsupported));
    }
}

#[test]
fn binaries_cannot_cross_product_family_revision_or_abi() {
    let t860 = Target::from_mali_id(0x0860_2000).unwrap();
    let g71 = Target::from_mali_id(0x6000_1000).unwrap();
    let program = Program {
        abi: ABI,
        target: t860,
        stage: Stage::Fragment,
        code: &[1; 32],
        entry: 16,
        scratch_bytes: 0,
    };
    assert_eq!(program.validate(t860), Ok(()));
    for target in [
        g71,
        Target::from_mali_id(0x0860_2001).unwrap(),
        Target::VirglTgsi,
    ] {
        assert_eq!(program.validate(target), Err(Error::Unsupported));
    }
    assert_eq!(
        Program {
            abi: ABI + 1,
            ..program
        }
        .validate(t860),
        Err(Error::Unsupported)
    );
    assert_eq!(Target::from_mali_id(0xffff_ffff), Err(Error::Unsupported));
    assert_eq!(Target::from_mali_id(0), Err(Error::Unsupported));
    assert_eq!(
        Program {
            entry: 32,
            ..program
        }
        .validate(t860),
        Err(Error::Invalid)
    );
    assert_eq!(
        Program {
            scratch_bytes: 1,
            ..program
        }
        .validate(t860),
        Err(Error::Invalid)
    );
    assert_eq!(
        Program {
            entry: 1,
            ..program
        }
        .validate(t860),
        Err(Error::Invalid)
    );
}

#[test]
fn embedded_virgl_source_is_bounded_and_stage_specific() {
    let p = Program {
        abi: ABI,
        target: Target::VirglTgsi,
        stage: Stage::Vertex,
        code: b"VERT\nEND\n",
        entry: 0,
        scratch_bytes: 0,
    };
    assert_eq!(p.validate(Target::VirglTgsi), Ok(()));
    assert_eq!(
        Program {
            stage: Stage::Fragment,
            ..p
        }
        .validate(Target::VirglTgsi),
        Err(Error::Invalid)
    );
    assert_eq!(
        Program {
            code: b"VERT\n\0",
            ..p
        }
        .validate(Target::VirglTgsi),
        Err(Error::Invalid)
    );
    assert_eq!(
        Program { code: &[], ..p }.validate(Target::VirglTgsi),
        Err(Error::Capacity)
    );
}
