use gen_graphics::{GraphicsError, instance::Pipeline};
use ogen_t40_port::gpu::{
    bifrost::{GPU_ID, GpuRange},
    programs::{CODE_BYTES, Kind, Library, USED_BYTES},
};

fn library() -> Library {
    Library::new(GPU_ID, GpuRange::new(0x200000, CODE_BYTES).unwrap()).unwrap()
}

#[test]
fn current_optics_and_the_frozen_qualification_fixture_cannot_be_substituted() {
    let reference = ogen_t40_port::gpu::shader_code::Kind::Materials.programs()[1].code;
    assert_eq!(
        reference,
        include_bytes!("../src/gpu/shaders/glass.frag.bin")
    );
    assert_eq!(
        Kind::Glass.code(),
        include_bytes!("../src/gpu/shaders/glass-liquid.frag.bin")
    );
    assert_ne!(Kind::Glass.code(), reference);
    assert_eq!((reference.len(), Kind::Glass.code().len()), (2112, 2144));
    assert_eq!(USED_BYTES, 9408);
}

#[test]
fn every_system_pipeline_matches_the_independent_xml_and_pinned_compiler() {
    let library = library();
    let rows: Vec<_> = include_str!("../../reference/gpu-system-programs.hex")
        .lines()
        .collect();
    assert_eq!(rows.len(), 7);
    for (index, kind) in Kind::ALL.into_iter().enumerate() {
        let reference: Vec<_> = rows[index]
            .split_whitespace()
            .map(|s| u64::from_str_radix(s, 16).unwrap())
            .collect();
        assert_eq!(reference[0], index as u64);
        let state = library.state(kind).unwrap();
        assert_eq!(state.kind(), kind);
        assert_eq!(state.words(), &reference[1..], "{kind:?}");
    }
    for (pipeline, kind) in [
        (Pipeline::Geometry, Kind::Geometry),
        (Pipeline::Texture, Kind::Texture),
        (Pipeline::Layer, Kind::Layer),
        (Pipeline::Glass, Kind::Glass),
        (Pipeline::Backdrop, Kind::Backdrop),
    ] {
        assert_eq!(Kind::from_pipeline(pipeline), kind);
    }
}

fn equation(function: u64, src: f64, dst: f64, alpha: f64) -> f64 {
    // Decode the v6 expression independently. Compare actual RGB/alpha output,
    // not just constants which could duplicate a wrong encoder definition.
    let mut a = match function & 3 {
        1 => 0.,
        2 => src,
        3 => dst,
        _ => panic!("A"),
    };
    let mut b = match (function >> 4) & 3 {
        0 => src - dst,
        1 => src + dst,
        2 => src,
        3 => dst,
        _ => unreachable!(),
    };
    let mut c = match (function >> 8) & 7 {
        1 => 0.,
        2 => src,
        3 => dst,
        4 => 2. * src,
        5 => alpha,
        _ => panic!("C"),
    };
    if function & 8 != 0 {
        a = -a;
    }
    if function & 128 != 0 {
        b = -b;
    }
    if function & 2048 != 0 {
        c = 1. - c;
    }
    a + b * c
}

#[test]
fn straight_premultiplied_and_opaque_pipelines_keep_their_actual_alpha_semantics() {
    for kind in Kind::ALL.into_iter().filter(|k| *k != Kind::Vertex) {
        let state = library().state(kind).unwrap();
        let rgb = state.words()[8] >> 32;
        let alpha = rgb >> 12;
        for a in [0., 1. / 255., 0.25, 0.5, 254. / 255., 1.] {
            for (s, d) in [(0., 0.), (0.2, 0.7), (1., 0.), (0., 1.), (1., 1.)] {
                let premultiplied = kind == Kind::Layer;
                let opaque = kind == Kind::Backdrop;
                let input = if premultiplied { s * a } else { s };
                let expected = if opaque { s } else { s * a + d * (1. - a) };
                assert!(
                    (equation(rgb, input, d, a) - expected).abs() < 1e-12,
                    "{kind:?}"
                );
                let expected_alpha = if opaque { a } else { a + d * (1. - a) };
                assert!((equation(alpha, a, d, a) - expected_alpha).abs() < 1e-12);
                assert_eq!(state.words()[8] & 1, u64::from(!opaque));
                assert_eq!((state.words()[9] & 3) == 1, opaque);
                assert_eq!((state.words()[2] >> 19) & 1, u64::from(opaque));
            }
        }
    }
}

#[test]
fn library_cannot_stage_partial_code_or_exceed_its_owned_mapping() {
    assert!(matches!(
        Library::new(GPU_ID ^ 1, GpuRange::new(0x200000, CODE_BYTES).unwrap()),
        Err(GraphicsError::Unsupported)
    ));
    assert!(Library::new(GPU_ID, GpuRange::new(0x200000, 8192).unwrap()).is_err());
    let library = library();
    let mut short = vec![0xa5; CODE_BYTES - 1];
    assert_eq!(library.stage(&mut short), Err(GraphicsError::Capacity));
    assert!(short.iter().all(|v| *v == 0xa5));
    let mut bytes = vec![0xa5; CODE_BYTES + 64];
    library.stage(&mut bytes).unwrap();
    let mut at = 0;
    for kind in Kind::ALL {
        assert!(bytes[at..kind.offset()].iter().all(|b| *b == 0));
        at = kind.offset() + kind.code().len();
        assert_eq!(&bytes[kind.offset()..at], kind.code());
    }
    assert!(at <= USED_BYTES);
    #[cfg(feature = "lab-pixel-readback")]
    {
        assert!(bytes[at..USED_BYTES].iter().all(|b| *b == 0));
        let flat = ogen_t40_port::gpu::shader_code::CODE;
        assert_eq!(&bytes[USED_BYTES..USED_BYTES + flat.len()], flat);
        at = USED_BYTES + flat.len();
    }
    assert!(bytes[at..CODE_BYTES].iter().all(|b| *b == 0));
    assert!(bytes[CODE_BYTES..].iter().all(|b| *b == 0xa5));
}
