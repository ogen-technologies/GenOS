use gen_hal::{InputEvent, TouchPhase, input::AbsolutePointer, viewport::Viewport};

#[test]
fn power_edge_survives_overload_and_discards_inputs_from_the_previous_screen() {
    let mut queue = gen_hal::input::EventQueue::<2>::new();
    let power = InputEvent::SystemButton(gen_hal::SystemButton::Power);
    queue.push(InputEvent::KeyPress(gen_hal::KeyCode::Enter));
    queue.push(InputEvent::KeyPress(gen_hal::KeyCode::One));
    queue.push(power);
    queue.push(power);
    queue.push(InputEvent::KeyPress(gen_hal::KeyCode::Enter));
    assert_eq!(queue.pop(), Some(power));
    assert!(matches!(
        queue.pop(),
        Some(InputEvent::Touch {
            phase: TouchPhase::Cancel,
            ..
        })
    ));
    assert_eq!(queue.pop(), None);
    queue.push(InputEvent::Touch {
        x: 12,
        y: 12,
        phase: TouchPhase::Up,
    });
    assert_eq!(queue.pop(), None);
    queue.push(InputEvent::Touch {
        x: 12,
        y: 12,
        phase: TouchPhase::Down,
    });
    assert!(matches!(
        queue.pop(),
        Some(InputEvent::Touch {
            phase: TouchPhase::Down,
            ..
        })
    ));
}
#[test]
fn pointer_is_emitted_only_after_a_complete_syn_report() {
    let mut p = AbsolutePointer::new((0, 32767), (0, 32767), (800, 1280)).unwrap();
    assert_eq!(p.feed(3, 0, 32767), None);
    assert_eq!(p.feed(1, 272, 1), None);
    assert_eq!(p.feed(0, 0, 0), None);
    p.feed(3, 1, 32767);
    assert_eq!(
        p.feed(0, 0, 0),
        Some(InputEvent::Touch {
            x: 799,
            y: 1279,
            phase: TouchPhase::Down
        })
    );
    p.feed(1, 272, 0);
    assert_eq!(
        p.feed(0, 0, 0),
        Some(InputEvent::Touch {
            x: 799,
            y: 1279,
            phase: TouchPhase::Up
        })
    );
}
#[test]
fn dropped_or_invalid_reports_cancel_the_gesture() {
    let mut p = AbsolutePointer::new((0, 32767), (0, 32767), (480, 800)).unwrap();
    p.feed(3, 0, 0);
    p.feed(3, 1, 0);
    p.feed(1, 272, 1);
    p.feed(0, 0, 0);
    assert!(matches!(
        p.feed(0, 3, 0),
        Some(InputEvent::Touch {
            phase: TouchPhase::Cancel,
            ..
        })
    ));
    p.feed(1, 272, 0);
    assert_eq!(p.feed(0, 0, 0), None);
    assert!(matches!(
        p.feed(3, 0, u32::MAX),
        Some(InputEvent::Touch {
            phase: TouchPhase::Cancel,
            ..
        })
    ));
}
#[test]
fn viewport_matches_render_geometry_and_rejects_letterbox_taps() {
    let v = Viewport::fit(800, 1280, 480, 800).unwrap();
    assert_eq!((v.left, v.top, v.width, v.height), (16, 0, 768, 1280));
    assert_eq!(v.logical_point(0, 600), None);
    assert_eq!(v.logical_point(799, 600), None);
    assert_eq!(v.logical_point(16, 0), Some((0, 0)));
    assert_eq!(v.logical_point(783, 1279), Some((479, 799)));
    assert_eq!(v.logical_point(u32::MAX, u32::MAX), None);
    assert!(Viewport::fit(usize::MAX, 800, 480, 800).is_none());
}

#[test]
fn captured_drag_maps_letterbox_edges_but_never_accepts_invalid_physical_points() {
    let viewport = gen_hal::viewport::Viewport::fit(800, 1280, 480, 800).unwrap();
    assert_eq!(viewport.logical_point(4, 640), None);
    assert_eq!(viewport.logical_drag_point(4, 640), Some((0, 400)));
    assert_eq!(viewport.logical_drag_point(795, 640), Some((479, 400)));
    assert_eq!(viewport.logical_drag_point(800, 640), None);
    assert_eq!(viewport.logical_drag_point(u32::MAX, u32::MAX), None);
    assert_eq!(viewport.logical_drag_point(100, 1280), None);
}

#[test]
fn frame_stalls_do_not_overwrite_edges_or_swipe_excursions() {
    use gen_hal::input::EventQueue;
    let mut queue = EventQueue::<256>::new();
    for frame in 0..8 {
        queue.push(InputEvent::Touch {
            x: 240,
            y: 384,
            phase: TouchPhase::Down,
        });
        for x in 0..120 {
            queue.push(InputEvent::Touch {
                x,
                y: 384,
                phase: TouchPhase::Move,
            });
        }
        queue.push(InputEvent::Touch {
            x: 240,
            y: 384,
            phase: TouchPhase::Up,
        });
        assert!(matches!(
            queue.pop(),
            Some(InputEvent::Touch {
                phase: TouchPhase::Down,
                ..
            })
        ));
        for x in 0..120 {
            assert_eq!(
                queue.pop(),
                Some(InputEvent::Touch {
                    x,
                    y: 384,
                    phase: TouchPhase::Move
                }),
                "frame {frame}"
            );
        }
        assert!(matches!(
            queue.pop(),
            Some(InputEvent::Touch {
                phase: TouchPhase::Up,
                ..
            })
        ));
        assert_eq!(queue.pop(), None);
    }
}

#[test]
fn input_queue_exhaustion_cancels_instead_of_fabricating_a_tap() {
    use gen_hal::input::EventQueue;
    let mut queue = EventQueue::<4>::new();
    let event = |phase, x| InputEvent::Touch { x, y: 384, phase };
    queue.push(event(TouchPhase::Down, 240));
    assert_eq!(queue.pop(), Some(event(TouchPhase::Down, 240)));
    for x in [250, 280, 200, 150, 240] {
        queue.push(event(TouchPhase::Move, x));
    }
    queue.push(event(TouchPhase::Up, 240));
    assert!(matches!(
        queue.pop(),
        Some(InputEvent::Touch {
            phase: TouchPhase::Cancel,
            ..
        })
    ));
    assert_eq!(queue.pop(), None);
    queue.push(event(TouchPhase::Move, 240));
    assert_eq!(queue.pop(), None, "resynchronise on an explicit new down");
    queue.push(event(TouchPhase::Down, 240));
    queue.push(event(TouchPhase::Up, 240));
    assert_eq!(queue.pop(), Some(event(TouchPhase::Down, 240)));
    assert_eq!(queue.pop(), Some(event(TouchPhase::Up, 240)));
}

#[test]
fn collection_time_survives_queueing_and_cancellation_keeps_its_cause_time() {
    use gen_hal::{InputSample, input::EventQueue};
    let mut q = EventQueue::<2>::new();
    let event = |phase| InputEvent::Touch {
        x: 100,
        y: 120,
        phase,
    };
    q.push_at(event(TouchPhase::Down), 1000);
    q.push_at(event(TouchPhase::Move), 17000);
    assert_eq!(
        q.pop_sample(),
        Some(InputSample::observed(event(TouchPhase::Down), 1000))
    );
    assert_eq!(q.pop_sample().unwrap().observed_at_us, Some(17000));
    q.push_at(event(TouchPhase::Move), 17000);
    q.push_at(event(TouchPhase::Up), 17000);
    assert_eq!(q.pop_sample().unwrap().observed_at_us, Some(17000));
    assert_eq!(q.pop_sample().unwrap().observed_at_us, Some(17000));
    q.push_at(event(TouchPhase::Down), 20000);
    q.push_at(event(TouchPhase::Move), 30000);
    q.push_at(event(TouchPhase::Up), 40000);
    let cancel = q.pop_sample().unwrap();
    assert!(matches!(
        cancel.event,
        InputEvent::Touch {
            phase: TouchPhase::Cancel,
            ..
        }
    ));
    assert_eq!(cancel.observed_at_us, Some(40000));
    assert_eq!(q.pop_sample(), None);
    let power = InputEvent::SystemButton(gen_hal::SystemButton::Power);
    q.push_at(power, 50000);
    assert_eq!(q.pop_sample(), Some(InputSample::observed(power, 50000)));
    assert_eq!(q.pop_sample().unwrap().observed_at_us, Some(50000));
}
