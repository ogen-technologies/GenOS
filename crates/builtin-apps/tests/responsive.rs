use gen_app_contract::{scene::*, *};
use gen_builtin_apps::{Kind, Services, handle};

struct Host {
    viewport: ViewportMetrics,
    offset: u32,
    data: Option<Vec<u8>>,
    writes: usize,
}
impl Services for Host {
    fn viewport(&self) -> Option<ViewportMetrics> {
        Some(self.viewport)
    }
    fn scroll_offset(&self) -> u32 {
        self.offset
    }
    fn context(&self) -> system::SystemContext {
        system::SystemContext {
            account: true,
            ..Default::default()
        }
    }
    fn read(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        let data = self.data.as_ref().ok_or(AppError::NotFound)?;
        out[..data.len()].copy_from_slice(data);
        Ok(data.len())
    }
    fn write(&mut self, data: &[u8]) -> Result<(), AppError> {
        self.writes += 1;
        self.data = Some(data.to_vec());
        Ok(())
    }
    fn resource(&mut self, _: Resource) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}
fn host(width: u16, height: u16) -> Host {
    Host {
        viewport: ViewportMetrics {
            width,
            height,
            revision: 1,
            ..ViewportMetrics::legacy()
        },
        offset: 0,
        data: None,
        writes: 0,
    }
}

#[test]
fn native_apps_reflow_without_rescaling_text_or_losing_scrollable_content() {
    for kind in [
        Kind::Atlas,
        Kind::Camera,
        Kind::Notes,
        Kind::Phone,
        Kind::Contacts,
        Kind::Messages,
    ] {
        for width in [320, 480, 800, 1280, 1600] {
            for height in [160, 400, 640, 800, 1200] {
                let mut host = host(width, height);
                let scene = handle(kind, AppEvent::Start, &mut host);
                assert_eq!(
                    scene.viewport,
                    Some(host.viewport),
                    "{kind:?} {width}x{height}"
                );
                assert!(
                    scene.nodes.iter().any(Option::is_some),
                    "empty {kind:?} {width}x{height}"
                );
                scene.validate().unwrap();
                assert!(
                    scene
                        .nodes
                        .iter()
                        .flatten()
                        .filter(|n| n.kind.circular())
                        .all(|n| n.width == n.height && n.width >= 44)
                );
                let document = scene.scroll.unwrap();
                assert_eq!(document.content_height, u32::from(height.max(640)));
                host.offset = document.maximum(height);
                let after = handle(kind, AppEvent::ScrollWindow(host.offset), &mut host);
                assert_eq!(after.scroll.unwrap().offset, host.offset);
                assert_eq!(
                    after.nodes, scene.nodes,
                    "scroll must retain native document geometry"
                );
                assert_eq!(host.writes, 0, "layout is not a private-data mutation");
            }
        }
    }
}

#[test]
fn contact_editor_and_confirmation_remain_valid_at_small_and_wide_sizes() {
    for width in [320, 480, 1280] {
        let mut host = host(width, 360);
        let edit = handle(Kind::Contacts, AppEvent::Activate(31), &mut host);
        edit.validate().unwrap();
        assert!(
            edit.nodes
                .iter()
                .flatten()
                .any(|n| n.id == 1 && n.kind.input())
        );
        let before = host.data.clone();
        host.viewport.revision = 2;
        host.viewport.width = 800;
        let metrics = host.viewport;
        let resized = handle(
            Kind::Contacts,
            AppEvent::ViewportChanged(metrics),
            &mut host,
        );
        resized.validate().unwrap();
        assert_eq!(host.data, before, "reflow must preserve the draft");
        assert_eq!(resized.navigation.route, edit.navigation.route);
        assert_eq!(resized.navigation.parent, edit.navigation.parent);
        assert_eq!(resized.navigation.change, NavigationChange::Keep);
    }
}

#[test]
fn in_place_composition_erases_retained_private_nodes_including_failure_views() {
    for kind in [
        Kind::Atlas,
        Kind::Camera,
        Kind::Notes,
        Kind::Phone,
        Kind::Contacts,
        Kind::Messages,
    ] {
        let mut scene = AppScene {
            title: Text::literal("old private scene"),
            ..AppScene::default()
        };
        scene.nodes[31] = Some(Node {
            id: 60000,
            kind: NodeKind::Label,
            x: 0,
            y: 0,
            width: 80,
            height: 40,
            text: Text::literal("old private node"),
            value: 121,
        });
        let mut services = host(800, 400);
        gen_builtin_apps::handle_into(kind, AppEvent::Start, &mut services, &mut scene);
        scene.validate().unwrap();
        assert!(scene.nodes[31].is_none());
        assert!(
            !scene
                .nodes
                .iter()
                .flatten()
                .any(|n| n.text.as_str() == "old private node")
        );
        assert_eq!(services.writes, 0);
        // Corrupt private storage takes the unavailable path through the same
        // borrowed scene, and must also erase the preceding editable document.
        if kind != Kind::Atlas {
            services.data = Some(vec![0xff]);
            gen_builtin_apps::handle_into(kind, AppEvent::Start, &mut services, &mut scene);
            scene.validate().unwrap();
            assert!(
                scene
                    .nodes
                    .iter()
                    .flatten()
                    .any(|n| n.kind == NodeKind::Symbol)
            );
            assert!(!scene.nodes.iter().flatten().any(|n| n.kind.input()));
        }
    }
}
