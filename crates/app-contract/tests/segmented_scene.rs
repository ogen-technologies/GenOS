use gen_app_contract::{
    AppError, Text,
    scene::{AppEvent, AppScene, Node, NodeKind, SCENE_BYTES, ViewportMetrics, segmented::*},
};
fn viewport() -> ViewportMetrics {
    ViewportMetrics {
        revision: 1,
        ..ViewportMetrics::legacy()
    }
}
fn scene(start: u16, count: usize) -> AppScene {
    let mut scene = AppScene {
        viewport: Some(viewport()),
        ..AppScene::default()
    };
    for (index, slot) in scene.nodes.iter_mut().take(count).enumerate() {
        *slot = Some(Node {
            id: start + index as u16,
            kind: NodeKind::Label,
            x: 0,
            y: 0,
            width: 20,
            height: 20,
            text: Text::new("bounded").unwrap(),
            value: 0,
        });
    }
    scene
}
#[test]
fn bounded_wire_and_all_old_scene_budgets_are_unchanged() {
    assert_eq!(gen_app_contract::scene::NODE_CAPACITY, 32);
    assert_eq!(SCENE_BYTES, 4096);
    assert!(core::mem::size_of::<AppScene>() <= 4096);
    let value = Begin::for_nodes(4, 128).unwrap();
    assert_eq!(value.segments, 4);
    assert_eq!(Begin::for_nodes(4, 129), Err(AppError::Capacity));
    let mut wire = [0; BEGIN_BYTES];
    assert_eq!(value.encode(&mut wire), Ok(BEGIN_BYTES));
    assert_eq!(Begin::decode(&wire), Ok(value));
    for n in 0..BEGIN_BYTES {
        assert!(Begin::decode(&wire[..n]).is_err());
    }
    wire[6] = 1;
    assert_eq!(Begin::decode(&wire), Err(AppError::Invalid));
    for generation in [0, GENERATION_MAX + 1] {
        assert!(
            Segment {
                generation,
                index: 0
            }
            .tag()
            .is_err()
        );
    }
    for index in 0..4 {
        let s = Segment {
            generation: GENERATION_MAX,
            index,
        };
        assert_eq!(Segment::from_tag(s.tag().unwrap()), Ok(s));
    }
    let scene = scene(1, 32);
    let mut out = [0; SCENE_BYTES];
    let n = scene.encode(&mut out).unwrap();
    assert!(n <= SCENE_BYTES);
    assert_eq!(AppScene::decode(&out[..n]), Ok(scene));
}
#[test]
fn pointer_sample_has_exact_bounded_wire_and_never_carries_authority() {
    let sample = PointerSample {
        node: 50,
        pointer: 0,
        phase: PointerPhase::Move,
        x: 479,
        y: -1,
        timestamp: 123,
        viewport_revision: 1,
        scene_generation: 8,
    };
    let mut wire = [0; gen_app_contract::scene::EVENT_BYTES];
    let n = AppEvent::Pointer(sample).encode(&mut wire).unwrap();
    assert_eq!(n, 33);
    assert_eq!(AppEvent::decode(&wire[..n]), Ok(AppEvent::Pointer(sample)));
    for end in 0..n {
        assert!(AppEvent::decode(&wire[..end]).is_err());
    }
    for bad in [
        PointerSample {
            pointer: 1,
            ..sample
        },
        PointerSample { node: 0, ..sample },
        PointerSample {
            viewport_revision: 0,
            ..sample
        },
        PointerSample {
            scene_generation: 0,
            ..sample
        },
    ] {
        assert!(bad.validate().is_err());
    }
    wire[4] = 4;
    assert!(AppEvent::decode(&wire[..n]).is_err());
}
#[cfg(feature = "metadata")]
mod retained {
    use super::*;
    use gen_app_contract::AppId;
    fn owner() -> Owner {
        Owner {
            application: AppId::Notes,
            instance: 9,
            epoch: 10,
        }
    }
    #[test]
    fn full_128_nodes_publish_atomically_and_ids_are_global() {
        let mut assembly = Assembler::new(owner());
        assembly
            .begin(
                owner(),
                Begin {
                    generation: 1,
                    segments: 4,
                },
            )
            .unwrap();
        for index in 0..4 {
            assembly
                .segment(
                    owner(),
                    Segment {
                        generation: 1,
                        index,
                    },
                    scene(1 + u16::from(index) * 32, 32),
                )
                .unwrap();
            if index < 3 {
                assert!(matches!(assembly.commit(owner(), 1), Err(AppError::Busy)));
            }
        }
        let set = assembly.commit(owner(), 1).unwrap();
        assert_eq!(set.nodes().count(), 128);
        assert_eq!(set.nodes().last().unwrap().id, 128);
        assert!(set.retained_bytes() <= 4 * 4096 + 128);
        assert!(matches!(
            assembly.commit(owner(), 1),
            Err(AppError::Invalid)
        ));
    }
    #[test]
    fn wrong_owner_stale_segments_duplicate_ids_and_header_mismatch_are_refused() {
        let who = owner();
        let foreign = Owner {
            application: AppId::Camera,
            ..who
        };
        let mut assembly = Assembler::new(who);
        assert_eq!(
            assembly.begin(
                foreign,
                Begin {
                    generation: 1,
                    segments: 2
                }
            ),
            Err(AppError::StaleInstance)
        );
        assembly
            .begin(
                who,
                Begin {
                    generation: 1,
                    segments: 2,
                },
            )
            .unwrap();
        assembly
            .segment(
                who,
                Segment {
                    generation: 1,
                    index: 0,
                },
                scene(1, 32),
            )
            .unwrap();
        assert_eq!(
            assembly.segment(
                foreign,
                Segment {
                    generation: 1,
                    index: 1
                },
                scene(33, 1)
            ),
            Err(AppError::StaleInstance)
        );
        assert_eq!(
            assembly.segment(
                who,
                Segment {
                    generation: 2,
                    index: 1
                },
                scene(33, 1)
            ),
            Err(AppError::StaleInstance)
        );
        assert_eq!(
            assembly.segment(
                who,
                Segment {
                    generation: 1,
                    index: 0
                },
                scene(1, 32)
            ),
            Err(AppError::Invalid)
        );
        assert_eq!(
            assembly.segment(
                who,
                Segment {
                    generation: 1,
                    index: 1
                },
                scene(32, 1)
            ),
            Err(AppError::Invalid)
        );
        let mut different = scene(33, 1);
        different.chrome.can_go_back = true;
        assert_eq!(
            assembly.segment(
                who,
                Segment {
                    generation: 1,
                    index: 1
                },
                different
            ),
            Err(AppError::Invalid)
        );
        assembly.abort(who, 1).unwrap();
        assert_eq!(
            assembly.begin(
                who,
                Begin {
                    generation: 1,
                    segments: 1
                }
            ),
            Err(AppError::StaleInstance)
        );
        assembly
            .begin(
                who,
                Begin {
                    generation: 2,
                    segments: 1,
                },
            )
            .unwrap();
        assembly
            .segment(
                who,
                Segment {
                    generation: 2,
                    index: 0,
                },
                scene(90, 1),
            )
            .unwrap();
        assert_eq!(
            assembly.commit(who, 2).unwrap().nodes().next().unwrap().id,
            90
        );
    }
    #[test]
    fn sparse_segments_and_global_vector_overload_never_become_a_scene_set() {
        assert!(SceneSet::from_segments(1, [scene(1, 1), scene(2, 1)]).is_err());
        let mut first = scene(1, 32);
        let n = first.nodes[0].as_mut().unwrap();
        n.kind = NodeKind::Vector;
        n.width = 256;
        n.height = 128;
        n.value = 1;
        let mut second = scene(33, 1);
        let n = second.nodes[0].as_mut().unwrap();
        n.kind = NodeKind::Vector;
        n.width = 1;
        n.height = 1;
        n.value = 1;
        assert!(matches!(
            SceneSet::from_segments(1, [first, second]),
            Err(AppError::Capacity)
        ));
    }
    #[test]
    fn local_changes_in_the_fourth_chunk_preserve_a_128_bit_damage_mask() {
        let old = SceneSet::from_segments(1, (0..4).map(|i| scene(1 + i * 32, 32))).unwrap();
        let new = SceneSet::from_segments(
            2,
            (0..4).map(|i| {
                let mut s = scene(1 + i * 32, 32);
                if i == 3 {
                    s.nodes[31].as_mut().unwrap().text = Text::new("updated").unwrap();
                }
                s
            }),
        )
        .unwrap();
        assert_eq!(
            new.difference(&old),
            Difference::Content {
                nodes: 1u128 << 127
            }
        );
    }
}
