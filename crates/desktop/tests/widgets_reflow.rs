use gen_desktop::{
    data::Field,
    widgets::{Board, CAPACITY, CELLS, Plan, PlanError, VERSION, Widget},
};
#[test]
fn four_mini_cards_fit_a_single_row_and_preserve_identities_on_reorder() {
    let mut plan = Plan {
        version: VERSION,
        items: [None; CAPACITY],
    };
    for i in 0..4 {
        plan.items[i] = Some(Widget::new(Field::Uptime, i as u8));
    }
    let mut board = Board::new();
    board.apply(plan).unwrap();
    let moved = board.placement(3, 0).unwrap();
    assert_eq!(board.plan(), plan);
    assert_eq!(
        moved.items[..4]
            .iter()
            .map(|w| w.unwrap().cell)
            .collect::<Vec<_>>(),
        [1, 2, 3, 0]
    );
    board.apply(moved).unwrap();
    assert_eq!(board.plan(), moved);
}
#[test]
fn sparse_destinations_remain_exact_and_occupied_destinations_push_without_losing_bindings() {
    let mut board = Board::new();
    let original = board.plan();
    let p = board.placement(0, 80).unwrap();
    assert_eq!(p.items[0].unwrap().cell, 80);
    assert_eq!(p.items[1], original.items[1]);
    assert_eq!(p.items[2], original.items[2]);
    board.apply(p).unwrap();
    for target in [0, 2, 4, 8, 80] {
        let p = board.arrangement(0, target, 4, 2).unwrap();
        let mut checked = Board::new();
        checked.apply(p).unwrap();
        for i in 0..3 {
            assert_eq!(p.items[i].unwrap().field, original.items[i].unwrap().field);
        }
    }
}
#[test]
fn every_destination_and_size_is_admitted_even_when_all_twelve_slots_are_used() {
    let mut board = Board::new();
    while board.items().iter().any(Option::is_none) {
        board.add(Field::Uptime).unwrap();
    }
    for i in 0..CAPACITY {
        let mut w = board.items()[i].unwrap();
        w.span = 4;
        w.height = 2;
        board.update(i, Some(w)).unwrap();
    }
    for span in [1, 2, 4] {
        for height in [1, 2] {
            for slot in 0..CAPACITY {
                for target in 0..CELLS {
                    let p = board.arrangement(slot, target as u8, span, height).unwrap();
                    let mut check = Board::new();
                    check.apply(p).unwrap();
                    assert_eq!(
                        (p.items[slot].unwrap().span, p.items[slot].unwrap().height),
                        (span, height)
                    );
                    assert_eq!(p.items.iter().flatten().count(), CAPACITY);
                }
            }
        }
    }
}
#[test]
fn stacking_resizing_removal_and_extraction_preserve_bindings() {
    let mut board = Board::new();
    let before = board.plan();
    let stack = board.grouped(0, 1).unwrap();
    assert_eq!(board.plan(), before);
    board.apply(stack).unwrap();
    assert_eq!(board.plan().members(0).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(
        board.items()[0].unwrap().cell,
        board.items()[1].unwrap().cell
    );
    let mut w = board.items()[1].unwrap();
    w.span = 1;
    w.height = 1;
    board.update(1, Some(w)).unwrap();
    assert_eq!(board.items()[0].unwrap().span, 1);
    for i in 0..3 {
        assert_eq!(
            board.items()[i].unwrap().field,
            before.items[i].unwrap().field
        );
    }
    board.unstack(0).unwrap();
    assert_eq!(board.items()[0].unwrap().stack, 0);
    assert_eq!(board.items()[1].unwrap().stack, 0);
    board.apply(board.grouped(1, 2).unwrap()).unwrap();
    board.update(1, None).unwrap();
    assert_eq!(board.items()[2].unwrap().stack, 0);
    assert_eq!(board.add(Field::Decisions).unwrap(), 1);
}
#[test]
fn malformed_overlap_stack_and_geometry_are_atomic_and_full_board_stays_bounded() {
    let mut board = Board::new();
    let before = board.plan();
    for case in 0..5 {
        let mut bad = before;
        let w = bad.items[1].as_mut().unwrap();
        match case {
            0 => w.cell = 0,
            1 => w.stack = 13,
            2 => w.stack = 1,
            3 => w.height = 3,
            _ => w.span = 3,
        };
        assert!(board.apply(bad).is_err());
        assert_eq!(board.plan(), before);
    }
    while board.items().iter().any(Option::is_none) {
        board.add(Field::Uptime).unwrap();
    }
    assert_eq!(board.add(Field::Uptime), Err(PlanError::Full));
    assert_eq!(board.placement(CAPACITY, 0), Err(PlanError::Geometry));
    assert_eq!(board.placement(0, CELLS as u8), Err(PlanError::Geometry));
    for i in 0..CAPACITY {
        let mut w = board.items()[i].unwrap();
        w.span = 4;
        w.height = 2;
        board.update(i, Some(w)).unwrap();
    }
    for slot in 0..CAPACITY {
        for target in [0, 3, 16, 95] {
            let p = board.placement(slot, target).unwrap();
            let mut checked = Board::new();
            checked.apply(p).unwrap();
            assert_eq!(checked.items().iter().flatten().count(), CAPACITY);
        }
    }
}
#[test]
fn old_two_column_board_migrates_without_overlap_or_losing_style() {
    let mut plan = Plan {
        version: 1,
        items: [None; CAPACITY],
    };
    for i in 0..CAPACITY {
        plan.items[i] = Some(Widget::new(Field::Uptime, i as u8));
    }
    let mut board = Board::new();
    board.apply(plan).unwrap();
    assert_eq!(board.plan().version, VERSION);
    for i in 0..CAPACITY {
        let w = board.items()[i].unwrap();
        assert_eq!(
            (w.cell, w.span, w.height),
            (((i / 2) * 8 + (i % 2) * 2) as u8, 2, 2)
        );
    }
}
