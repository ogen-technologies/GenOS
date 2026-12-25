#[path = "../../ui/tests/support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId, AppInstanceId,
    scene::{
        ViewportMetrics,
        segmented::{PointerPhase as P, PointerSample},
    },
};
use gen_policy::App;
use gen_runtime::dispatch::{
    Queue,
    pointer::{Admission as A, CAPACITY, Event, Input, Inputs, ProjectionStamp, Scope, Viewport},
};
fn scope() -> Scope {
    Scope {
        epoch: 1,
        app: AppId::Studio,
        instance: AppInstanceId {
            subject: App::Notes,
            generation: 1,
        },
        request: 8,
    }
}
fn sample(phase: P, x: i32, y: i32, time: u64) -> PointerSample {
    PointerSample {
        node: 50,
        pointer: 0,
        phase,
        x,
        y,
        timestamp: time,
        viewport_revision: 1,
        scene_generation: 7,
    }
}
fn input(order: u64, p: PointerSample) -> Input {
    Input {
        order,
        scope: scope(),
        event: Event::Pointer(p),
    }
}
#[test]
fn straight_runs_coalesce_but_reversals_and_turns_preserve_threshold_excursions_and_order() {
    let mut queue = Inputs::new();
    assert_eq!(queue.push(input(1, sample(P::Down, 0, 0, 1)), 0), A::Queued);
    assert_eq!(
        queue.push(input(2, sample(P::Move, 10, 0, 2)), 1),
        A::Queued
    );
    assert_eq!(
        queue.push(input(3, sample(P::Move, 20, 0, 3)), 2),
        A::Coalesced
    );
    assert_eq!(queue.push(input(4, sample(P::Move, 0, 0, 4)), 3), A::Queued);
    assert_eq!(
        queue.push(input(5, sample(P::Move, 0, 20, 5)), 4),
        A::Queued
    );
    assert_eq!(queue.push(input(6, sample(P::Up, 0, 0, 6)), 5), A::Queued);
    let items: Vec<_> = std::iter::from_fn(|| queue.pop()).collect();
    assert_eq!(
        items.iter().map(|i| i.order).collect::<Vec<_>>(),
        [1, 3, 4, 5, 6]
    );
    let poses: Vec<_> = items
        .iter()
        .map(|i| {
            let Event::Pointer(p) = i.event else { panic!() };
            (p.phase, p.x, p.y)
        })
        .collect();
    assert_eq!(
        poses,
        [
            (P::Down, 0, 0),
            (P::Move, 20, 0),
            (P::Move, 0, 0),
            (P::Move, 0, 20),
            (P::Up, 0, 0)
        ]
    );
}
#[test]
fn another_actor_job_is_a_coalescing_barrier_and_both_queues_merge_by_the_same_ticket() {
    let mut queue = Inputs::new();
    let mut jobs = Queue::<u64, 4>::new();
    queue.push(input(1, sample(P::Down, 0, 0, 1)), 0);
    queue.push(input(2, sample(P::Move, 10, 0, 2)), 1);
    jobs.push(3).unwrap();
    assert_eq!(
        queue.push(input(4, sample(P::Move, 20, 0, 4)), 3),
        A::Queued
    );
    let vp = Input {
        order: 5,
        scope: scope(),
        event: Event::Viewport(Viewport {
            window_generation: 2,
            metrics: ViewportMetrics {
                revision: 2,
                ..ViewportMetrics::legacy()
            },
        }),
    };
    assert_eq!(queue.push(vp, 4), A::Queued);
    jobs.push(6).unwrap();
    queue.push(input(7, sample(P::Up, 20, 0, 7)), 6);
    let mut seen = Vec::new();
    while !queue.is_empty() || !jobs.is_empty() {
        if gen_runtime::dispatch::pointer::metadata_first(
            queue.front_order(),
            jobs.front().copied(),
        ) {
            seen.push(queue.pop().unwrap().order);
        } else {
            seen.push(jobs.pop().unwrap());
        }
    }
    assert_eq!(seen, [1, 2, 3, 4, 5, 6, 7]);
}
#[test]
fn a_full_move_queue_keeps_all_prior_samples_and_uses_its_reserved_cancel_slot() {
    let mut queue = Inputs::new();
    queue.push(input(1, sample(P::Down, 0, 0, 1)), 0);
    for n in 2..CAPACITY as u64 {
        assert_eq!(
            queue.push(
                input(n, sample(P::Move, n as i32, (n % 2) as i32, n)),
                n - 1
            ),
            A::Queued
        );
    }
    assert_eq!(
        queue.push(
            input(CAPACITY as u64, sample(P::Move, 99, 88, 20)),
            CAPACITY as u64 - 1
        ),
        A::Cancelled
    );
    assert_eq!(
        queue.push(input(17, sample(P::Up, 0, 0, 21)), 16),
        A::Rejected
    );
    let items: Vec<_> = std::iter::from_fn(|| queue.pop()).collect();
    assert_eq!(items.len(), CAPACITY);
    assert!(matches!(items.first().unwrap().event,Event::Pointer(p) if p.phase==P::Down));
    assert!(matches!(items.last().unwrap().event,Event::Pointer(p) if p.phase==P::Cancel));
}
#[test]
fn epoch_instance_source_request_and_timestamps_never_relabel_an_existing_capture() {
    let mut queue = Inputs::new();
    queue.push(input(1, sample(P::Down, 0, 0, 10)), 0);
    let mut wrong = input(2, sample(P::Move, 10, 0, 11));
    wrong.scope.instance.generation += 1;
    assert_eq!(queue.push(wrong, 1), A::Rejected);
    wrong = input(3, sample(P::Move, 10, 0, 11));
    wrong.scope.request += 1;
    assert_eq!(queue.push(wrong, 2), A::Rejected);
    assert_eq!(
        queue.push(input(4, sample(P::Move, 10, 0, 9)), 3),
        A::Cancelled
    );
    let _ = queue.pop();
    let last = queue.pop().unwrap();
    assert!(matches!(last.event,Event::Pointer(p) if p.phase==P::Cancel&&p.timestamp==10));
    queue.push(input(5, sample(P::Down, 0, 0, 12)), 4);
    queue.retire_app(AppId::Studio);
    assert!(queue.is_empty());
    queue.push(input(6, sample(P::Down, 0, 0, 12)), 5);
    queue.retire_epoch(2);
    assert!(queue.is_empty());
    let mut next = input(7, sample(P::Down, 0, 0, 13));
    next.scope.epoch = 2;
    assert_eq!(queue.push(next, 6), A::Queued);
}
#[test]
fn actual_input_queue_and_projection_reuse_perform_no_allocations_for_repeated_moves() {
    let mut queue = Inputs::new();
    let stamp = ProjectionStamp {
        registry: 3,
        privacy: 4,
        epoch: 1,
        display: 1,
        unlocked: true,
        changed: false,
    };
    let (_, counts) = allocations::measure(|| {
        for run in 0..32u64 {
            let first = run * 64 + 1;
            assert_eq!(
                queue.push(input(first, sample(P::Down, 0, 0, first)), first - 1),
                A::Queued
            );
            for n in 1..32 {
                let order = first + n;
                queue.push(input(order, sample(P::Move, n as i32, 0, order)), order - 1);
            }
            queue.push(
                input(first + 32, sample(P::Up, 31, 0, first + 32)),
                first + 31,
            );
            while queue.pop().is_some() {
                assert!(stamp.can_reuse(stamp));
            }
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    assert!(std::mem::size_of::<Inputs>() <= 4096);
    for next in [
        ProjectionStamp {
            registry: 4,
            ..stamp
        },
        ProjectionStamp {
            privacy: 5,
            ..stamp
        },
        ProjectionStamp { epoch: 2, ..stamp },
        ProjectionStamp {
            display: 2,
            ..stamp
        },
        ProjectionStamp {
            unlocked: false,
            ..stamp
        },
        ProjectionStamp {
            changed: true,
            ..stamp
        },
    ] {
        assert!(!stamp.can_reuse(next));
    }
    let dirty = ProjectionStamp {
        changed: true,
        ..stamp
    };
    assert!(!dirty.can_reuse(dirty));
}
