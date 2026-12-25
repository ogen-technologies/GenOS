use gen_app_contract::AppId;
use gen_desktop::windows::{Bounds, CAPACITY, Workspace};

#[test]
fn windows_keep_exact_identity_order_bounds_and_minimized_restore_without_eviction() {
    let work = Bounds::new(8, 76, 464, 556);
    let mut owner = Workspace::new(work);
    for id in [AppId::Notes, AppId::Camera, AppId::Atlas, AppId::Settings] {
        assert!(owner.open(id));
    }
    for id in [
        AppId::Phone,
        AppId::Contacts,
        AppId::Messages,
        AppId([200; 32]),
    ] {
        assert!(owner.open(id));
    }
    assert_eq!(owner.windows().count(), CAPACITY);
    assert!(
        !owner.open(AppId([201; 32])),
        "capacity cannot silently close another app"
    );
    owner.focus(AppId::Settings);
    assert_eq!(owner.focused(), Some(AppId::Settings));
    assert!(owner.place(AppId::Notes, Bounds::new(-500, -500, 10000, 10000)));
    assert_eq!(owner.get(AppId::Notes).unwrap().bounds, work);
    owner.place(AppId::Notes, Bounds::new(12, 90, 300, 350));
    owner.scroll(AppId::Notes, 50, 80);
    owner.focus(AppId::Notes);
    assert_eq!(owner.hit(60, 120).unwrap().app, AppId::Notes);
    owner.minimize(AppId::Notes);
    assert_eq!(owner.focused(), Some(AppId::Settings));
    assert!(owner.get(AppId::Notes).unwrap().minimized);
    owner.focus(AppId::Notes);
    let prior = owner.get(AppId::Notes).unwrap();
    assert_eq!(prior.scroll, 50);
    owner.maximize(AppId::Notes);
    assert_eq!(owner.get(AppId::Notes).unwrap().bounds, work);
    let maximized = owner.get(AppId::Notes).unwrap();
    owner.place(AppId::Notes, Bounds::new(80, 90, 260, 240));
    assert!(owner.restore_geometry(maximized));
    assert!(owner.get(AppId::Notes).unwrap().maximized());
    owner.maximize(AppId::Notes);
    assert_eq!(owner.get(AppId::Notes).unwrap().bounds, prior.bounds);
    assert_eq!(owner.windows().next_back().unwrap().app, AppId::Notes);
    owner.close(AppId::Notes);
    assert_eq!(owner.windows().count(), CAPACITY - 1);
    owner.clear();
    assert!(owner.windows().next().is_none());
    assert_eq!(owner.focused(), None);
}

#[test]
fn changing_work_area_revalidates_every_anchor_and_maximized_restore() {
    let mut owner = Workspace::new(Bounds::new(0, 60, 960, 700));
    owner.open(AppId::Notes);
    owner.maximize(AppId::Notes);
    assert!(!owner.set_work_area(Bounds::new(0, 0, 0, 0)));
    let small = Bounds::new(8, 76, 320, 300);
    assert!(owner.set_work_area(small));
    assert_eq!(owner.get(AppId::Notes).unwrap().bounds, small);
    owner.maximize(AppId::Notes);
    let restored = owner.get(AppId::Notes).unwrap().bounds;
    assert!(restored.x >= small.x && restored.y >= small.y);
    assert!(restored.x + restored.width <= small.x + small.width);
    assert!(restored.y + restored.height <= small.y + small.height);
    owner.scroll(AppId::Notes, 999, 50);
    assert_eq!(owner.get(AppId::Notes).unwrap().scroll, 50);
}

#[test]
fn generations_and_atlas_slots_survive_focus_but_reject_closed_geometry() {
    let mut owner = Workspace::new(Bounds::new(8, 76, 1264, 556));
    assert!(owner.open(AppId::Notes));
    let old = owner.get(AppId::Notes).unwrap();
    assert!(owner.open(AppId::Camera));
    let camera = owner.get(AppId::Camera).unwrap();
    assert_ne!(old.slot, camera.slot);
    owner.focus(AppId::Notes);
    assert_eq!(owner.get(AppId::Notes).unwrap().id(), old.id());
    owner.close(AppId::Notes);
    owner.open(AppId::Notes);
    let new = owner.get(AppId::Notes).unwrap();
    assert_ne!(old.id(), new.id());
    assert!(!owner.restore_geometry(old));
    owner.clear();
    owner.open(AppId::Notes);
    assert_ne!(owner.get(AppId::Notes).unwrap().id(), new.id());
}

#[test]
fn desktop_partial_placement_keeps_a_grabbable_title_and_snap_restores_exact_bounds() {
    use gen_desktop::windows::{Placement, PlacementPolicy, ResizeEdges, desktop_work_area};
    let work = desktop_work_area(1280, 720);
    assert_eq!(work, Bounds::new(8, 56, 1264, 588));
    let mut owner = Workspace::new(work).with_policy(PlacementPolicy::Desktop);
    owner.open(AppId::Notes);
    let original = Bounds::new(120, 100, 800, 460);
    owner.place(AppId::Notes, original);
    for x in [-10000, 10000] {
        owner.place(AppId::Notes, Bounds::new(x, 900, 800, 460));
        let b = owner.get(AppId::Notes).unwrap().bounds;
        assert!(b.x + b.width >= work.x + 272 && b.x <= work.x + work.width - 272);
        assert!(
            b.y >= work.y
                && b.y + gen_desktop::windows::DESKTOP_TITLEBAR_HEIGHT <= work.y + work.height
        );
    }
    owner.place(AppId::Notes, original);
    owner.snap(AppId::Notes, Placement::Left);
    assert_eq!(
        owner.get(AppId::Notes).unwrap().bounds,
        Bounds::new(8, 56, 632, 588)
    );
    owner.snap(AppId::Notes, Placement::Right);
    owner.snap(AppId::Notes, Placement::Floating);
    assert_eq!(owner.get(AppId::Notes).unwrap().bounds, original);
    owner.snap(AppId::Notes, Placement::Left);
    owner.set_work_area(desktop_work_area(800, 600));
    assert_eq!(
        owner.get(AppId::Notes).unwrap().bounds,
        Bounds::new(8, 56, 392, 468)
    );
    let b = ResizeEdges(ResizeEdges::LEFT | ResizeEdges::TOP).resized(
        original,
        600,
        400,
        (300, 240),
        (1000, 600),
    );
    assert_eq!(b, Bounds::new(620, 320, 300, 240));
    assert_eq!(b.x + b.width, original.x + original.width);
    assert_eq!(b.y + b.height, original.y + original.height);
}

#[test]
fn resize_saturates_extreme_public_deltas_and_tiny_workspaces_fit_safely() {
    use gen_desktop::windows::{PlacementPolicy, ResizeEdges};
    let r = ResizeEdges(ResizeEdges::LEFT | ResizeEdges::TOP).resized(
        Bounds::new(100, 100, 400, 300),
        i32::MIN,
        i32::MAX,
        (240, 220),
        (1000, 800),
    );
    assert_eq!((r.width, r.height), (1000, 220));
    let mut owner = Workspace::new(Bounds::new(0, 0, 2, 2)).with_policy(PlacementPolicy::Desktop);
    owner.open(AppId::Notes);
    owner.place(AppId::Notes, Bounds::new(-400, -400, 1000, 1000));
    assert_eq!(
        owner.get(AppId::Notes).unwrap().bounds,
        Bounds::new(0, 0, 2, 2)
    );
}

#[test]
fn ultrawide_execution_capacity_keeps_the_signed_client_abi_bounded() {
    use gen_desktop::windows::{desktop_client_capacity, desktop_work_area};
    assert_eq!(desktop_work_area(2292, 960), Bounds::new(8, 56, 2276, 828));
    assert_eq!(desktop_client_capacity(2292, 960), Some((1600, 740)));
    assert_eq!(desktop_client_capacity(1280, 720), Some((1248, 500)));
}
