//! True EL0 SVC32..35 with a registry-derived caller, without any storage fixture.
use super::*;
use alloc::boxed::Box;
use gen_app_contract::{
    AppId, AppManifest, ExecutableArchitecture, ExecutableTarget, FIELD_CAPACITY, Permissions,
    SURFACE_COMPACT, SURFACE_WINDOWED, Text, ViewportConstraints,
};
// Retire the boxed Shell construction frame before the independent Runtime
// fixture, just as the existing legacy probe phase does.
#[inline(never)]
pub(super) fn run(tasks: &mut Tasks) {
    let mut shell = Box::write(Box::<Shell>::new_uninit(), Shell::new());
    admin(&mut shell, "unlock");
    for (id, abi, argument, expected_nodes) in [
        (AppId([0x91; 32]), 6, 0, 128),
        (AppId([0x92; 32]), 5, 1, 32),
        (AppId([0x93; 32]), 6, 2, 32),
    ] {
        let target = ExecutableTarget {
            #[cfg(target_arch = "aarch64")]
            architecture: ExecutableArchitecture::Aarch64,
            #[cfg(target_arch = "x86_64")]
            architecture: ExecutableArchitecture::X86_64,
            surfaces: SURFACE_COMPACT | SURFACE_WINDOWED,
            viewport: ViewportConstraints {
                min_width: 320,
                min_height: 160,
                max_width: 1600,
                max_height: 1200,
            },
            required_inputs: 0,
        };
        let bundle = match argument {
            0 => "org.test.segmented128",
            1 => "org.test.segmentedlegacy",
            _ => "org.test.segmentedabort",
        };
        let manifest = AppManifest {
            bundle: Text::new(bundle).unwrap(),
            name: Text::literal("Scene test"),
            description: Text::EMPTY,
            version: 1,
            abi,
            permissions: Permissions::NONE,
            data_schema: 1,
            icon_color: 0x88ccbb,
            fields: [None; FIELD_CAPACITY],
            target: Some(target),
            integration: None,
        };
        shell
            .trusted_applications_mut()
            .activate_verified(id, [1; 32], manifest, [2; 32], timer::seconds())
            .unwrap();
        let instance = shell
            .trusted_applications_mut()
            .launch(id, timer::seconds())
            .unwrap();
        let before = DEVICE_IO.load(Ordering::Relaxed);
        AUDIT_USER_IO.store(true, Ordering::Release);
        let outcome = tasks.run_segmented_probe(&mut shell, instance, argument);
        AUDIT_USER_IO.store(false, Ordering::Release);
        assert_eq!(outcome, Outcome::Exit(0));
        assert_eq!(
            DEVICE_IO.load(Ordering::Relaxed),
            before,
            "scene SVC performed device I/O"
        );
        if abi == 6 {
            let set = tasks
                .take_scene_set()
                .expect("atomic segmented publication");
            assert_eq!(set.nodes().count(), expected_nodes);
            assert!(tasks.take_scene().is_none());
        } else {
            assert!(tasks.take_scene_set().is_none());
            assert_eq!(
                tasks.take_scene().unwrap().nodes.iter().flatten().count(),
                expected_nodes
            );
        }
        passed(if argument == 0 {
            "segmented-scene-128-atomic"
        } else if argument == 1 {
            "segmented-abi5-refused-legacy-preserved"
        } else {
            "segmented-abort-stale-generation"
        });
    }
    unsafe { tasks.reset() };
}
