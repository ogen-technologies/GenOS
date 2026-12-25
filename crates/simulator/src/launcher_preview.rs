//! Reproducible review traces rendered by the real UI. All records are synthetic.
//! PPMs are temporary inputs to export_ui_preview.py, never runtime assets.
use gen_app_contract::{
    AppError, AppId, AppManifest, Permissions, Resource, Text,
    communication::{Contact, Projection, Tab},
    scene::{AppEvent, AppScene},
    tasks::TaskIntent,
};
use gen_builtin_apps::{Kind, Services, handle};
use gen_desktop::{Desktop, orbit::Item, preferences::MAX_BYTES};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, Renderer, Screen, UiState};
use std::{fs, io, path::Path};

pub(super) const CLOCK: u64 = 1_793_700_000;
pub(super) const BATTERY: u8 = 78;

struct FixtureStore(Kind);
impl Services for FixtureStore {
    fn read(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        let mut record = gen_app_contract::local_data::Record::empty();
        let projection = projection();
        match self.0 {
            Kind::Phone => record.draft[1] = projection.dial,
            Kind::Messages => record.draft = [projection.recipient, projection.draft],
            Kind::Contacts => {
                for (to, from) in record.contacts.iter_mut().zip(projection.contacts) {
                    if let Some(contact) = from {
                        *to = [contact.name, contact.number];
                    }
                }
            }
            _ => return Err(AppError::Unsupported),
        }
        let bytes = out.try_into().map_err(|_| AppError::Invalid)?;
        record.encode(self.0 as u8, bytes)
    }
    fn write(&mut self, _: &[u8]) -> Result<(), AppError> {
        Ok(())
    }
    fn resource(&mut self, _: Resource) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}

fn projection() -> Projection {
    let mut value = Projection::EMPTY;
    value.available = true;
    for (i, name) in [
        "Alice Martin",
        "Hélène Durand",
        "Noah Bernard",
        "Inès Moreau",
        "Léa Laurent",
        "Hugo Petit",
        "Jade Robert",
        "Adam Simon",
    ]
    .into_iter()
    .enumerate()
    {
        value.contacts[i] = Some(Contact {
            id: i as u64 + 1,
            name: Text::literal(name),
            number: Text::literal("0102030405"),
            favorite: i < 2,
        });
    }
    value.recipient = Text::literal("0102030405");
    value.draft = Text::literal("On se retrouve à 18 h ?");
    value.dial = Text::literal("0102030405");
    value
}

fn fixture(part: &str) -> (Shell, UiState) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let with_tasks = matches!(
        part,
        "rail"
            | "rail-widgets"
            | "home-search"
            | "home-drop"
            | "home-reflow"
            | "shelf"
            | "header-app"
    );
    if with_tasks {
        // Thirteen separate identities exercise overflow, not duplicate icons.
        for i in 0..13u8 {
            let id = AppId([160 + i; 32]);
            shell
                .trusted_applications_mut()
                .activate_verified(
                    id,
                    [7; 32],
                    AppManifest {
                        target: None,
                        bundle: Text::new(&format!("preview.continuity{i}")).unwrap(),
                        name: Text::new(&format!("Atelier {:02}", i + 1)).unwrap(),
                        description: Text::literal("Données synthétiques d’aperçu"),
                        version: 1,
                        abi: 4,
                        data_schema: 1,
                        icon_color: 0x88ccbb + u32::from(i) * 0x030100,
                        permissions: Permissions::NONE,
                        fields: [None; gen_app_contract::FIELD_CAPACITY],
                        integration: None,
                    },
                    [160 + i; 32],
                    0,
                )
                .unwrap();
        }
    }
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut status = ui.status();
    status.utc_seconds = Some(CLOCK);
    status.battery_percent = Some(BATTERY);
    ui.set_status(status);
    if with_tasks {
        ui.activate(Action::ReducedMotion, 0);
        for i in 0..13u8 {
            let id = AppId([160 + i; 32]);
            let now = 10 + u64::from(i) * 20;
            let Some(Effect::Task(TaskIntent::Open { request, .. })) =
                ui.activate(Action::Launch(id), now)
            else {
                panic!("synthetic task must open")
            };
            assert!(ui.complete_application(id, request, AppScene::default(), now));
            ui.close(now + 1);
        }
        ui.navigate(Screen::Home, 400);
        ui.activate(Action::ReducedMotion, 400);
        assert_eq!(ui.open_task_count(), 13);
    }
    if part == "shelf" {
        let mut desktop = Desktop::new();
        let apps: Vec<_> = shell.applications().records().map(|r| r.id).collect();
        desktop.reconcile_library(&apps);
        let category = desktop.create_category(None, "Création").unwrap();
        for id in [
            AppId::Notes,
            AppId::Camera,
            AppId::Settings,
            AppId::Atlas,
            AppId([160; 32]),
            AppId([161; 32]),
            AppId([162; 32]),
        ] {
            desktop.place_in_category(id, category).unwrap();
        }
        let mut bytes = [0; MAX_BYTES];
        let n = desktop.encode_preferences(&mut bytes, false, false);
        ui.restore_preferences(&bytes[..n]).unwrap();
        ui.navigate(Screen::Applications, 400);
    }
    if part == "header-app" {
        ui.navigate(Screen::Applications, 400);
    }
    if part == "search" {
        let mut desktop = Desktop::new();
        let folder = desktop.group_favorite(AppId::Notes, "Atelier").unwrap();
        desktop
            .place_shortcut(Item::App(AppId::Atlas), Some(folder))
            .unwrap();
        desktop
            .place_shortcut(Item::App(AppId::Camera), Some(folder))
            .unwrap();
        let mut bytes = [0; MAX_BYTES];
        let n = desktop.encode_preferences(&mut bytes, false, false);
        ui.restore_preferences(&bytes[..n]).unwrap();
        ui.navigate(Screen::Applications, 100);
        ui.activate(Action::Folder(folder), 200);
    }
    (shell, ui)
}

struct Preview<'a, 'cache> {
    dir: &'a Path,
    part: &'static str,
    renderer: &'a mut Renderer<'cache>,
    pixels: &'a mut [u32],
    shell: Shell,
    ui: UiState,
    index: usize,
}
impl Preview<'_, '_> {
    fn still(&mut self, name: &str, now: u64) -> io::Result<()> {
        self.renderer
            .render(self.pixels, &mut self.ui, &self.shell, now);
        super::save_frame(
            &self.dir.join(format!("ui-adaptive-{name}.ppm")),
            self.pixels,
        )
    }
    fn hold(&mut self, rect: gen_ui::Rect, now: u64) {
        let (x, y) = (rect.x + rect.w / 2, rect.y + rect.h / 2);
        self.ui.pointer(x, y, Phase::Down, &self.shell, now);
        self.renderer
            .render(self.pixels, &mut self.ui, &self.shell, now + 500);
        self.ui.pointer(x, y, Phase::Up, &self.shell, now + 520);
        assert!(self.ui.editing(), "a real hold must enter edit mode");
        assert_eq!(self.ui.modal(), None);
    }
    fn save(&mut self, now: u64, stage: Option<&str>) -> io::Result<()> {
        self.renderer
            .render(self.pixels, &mut self.ui, &self.shell, now);
        super::save_frame(
            &self
                .dir
                .join(format!("continuity-{}/{:03}.ppm", self.part, self.index)),
            self.pixels,
        )?;
        if let Some(stage) = stage {
            super::save_frame(
                &self
                    .dir
                    .join(format!("ui-continuity-{}-{stage}.ppm", self.part)),
                self.pixels,
            )?;
        }
        self.index += 1;
        Ok(())
    }
    fn complete(&mut self, effect: Option<Effect>, now: u64) {
        match effect {
            Some(Effect::Communication(request)) => {
                assert!(
                    self.ui
                        .complete_communication(request.generation, projection())
                );
            }
            Some(Effect::Task(TaskIntent::Open { app: id, request })) => {
                let kind = match id {
                    AppId::Phone => Kind::Phone,
                    AppId::Contacts => Kind::Contacts,
                    AppId::Messages => Kind::Messages,
                    _ => panic!("preview requested an unexpected native owner"),
                };
                assert!(self.ui.complete_application(
                    id,
                    request,
                    handle(kind, AppEvent::Start, &mut FixtureStore(kind)),
                    now
                ));
                if let Some(Effect::Communication(request)) = self.ui.take_communication_request() {
                    assert!(
                        self.ui
                            .complete_communication(request.generation, projection())
                    );
                }
            }
            None => {}
            _ => panic!("preview unexpectedly requested an external operation"),
        }
    }
    fn action(&mut self, action: Action, now: u64) {
        let effect = self.ui.activate(action, now);
        self.complete(effect, now);
    }
    fn frames(&mut self, start: u64, end: u64) -> io::Result<()> {
        for now in (start..=end).step_by(20) {
            let stage = match now - start {
                120 if end - start == 240 => Some("middle"),
                240 if end - start == 240 => Some("end"),
                _ => None,
            };
            self.save(now, stage)?;
        }
        Ok(())
    }
}

pub fn export(dir: &Path, renderer: &mut Renderer<'_>, pixels: &mut [u32]) -> io::Result<()> {
    for part in [
        "controls",
        "rail",
        "rail-widgets",
        "home-search",
        "home-drop",
        "home-reflow",
        "shelf",
        "header-app",
        "communication",
        "communication-content",
        "search",
    ] {
        let (shell, ui) = fixture(part);
        let mut p = Preview {
            dir,
            part,
            renderer,
            pixels,
            shell,
            ui,
            index: 0,
        };
        if part == "communication-content" {
            p.action(Action::Communication(Tab::Calls), 100);
        }
        p.save(800, Some("begin"))?;
        match part {
            "controls" => {
                p.ui.open(Modal::Controls, 1000);
                p.frames(1000, 1240)?;
                p.ui.close(1280);
                p.frames(1280, 1380)?;
                p.ui.open(Modal::Controls, 1400);
                p.save(1400, Some("reversed"))?;
                p.frames(1420, 1640)?;
                assert_eq!(p.ui.modal(), Some(Modal::Controls));
            }
            "rail" | "rail-widgets" => {
                let y = gen_ui::HEIGHT as i32 / 2 + 48;
                let widgets = part == "rail-widgets";
                let x = if widgets { 60 } else { 420 };
                let sign = if widgets { 1 } else { -1 };
                p.ui.pointer(x, y, Phase::Down, &p.shell, 1000);
                for i in 1..=12 {
                    let now = 1000 + i as u64 * 20;
                    p.ui.pointer(x + sign * i * 20, y, Phase::Move, &p.shell, now);
                    p.save(now, (i == 6).then_some("middle"))?;
                }
                p.ui.pointer(x + sign * 240, y, Phase::Up, &p.shell, 1260);
                p.frames(1260, 1480)?;
                p.save(1500, Some("end"))?;
                assert_eq!(
                    p.ui.screen(),
                    if widgets {
                        Screen::Widgets
                    } else {
                        Screen::Applications
                    }
                );
                p.action(Action::CenterHome, 1540);
                p.frames(1540, 1640)?;
                p.save(1660, Some("reversed"))?;
                p.frames(1680, 1800)?;
                assert_eq!(p.ui.screen(), Screen::Home);
                assert_eq!(p.ui.open_task_count(), 13);
            }
            "header-app" => {
                p.action(Action::Launch(AppId::Settings), 1000);
                p.frames(1000, 1320)?;
                p.action(Action::Home, 1440);
                p.frames(1440, 1760)?;
                p.save(1800, Some("end"))?;
                assert_eq!(p.ui.screen(), Screen::Applications);
                assert_eq!(p.ui.header_date_progress(1800), 1024);
            }
            "home-search" => {
                p.ui.open_search(1000);
                assert_eq!(p.ui.open_tasks_opacity(p.ui.launcher_layout(1000)), 255);
                p.frames(1000, 1240)?;
                p.ui.close(1280);
                p.frames(1280, 1380)?;
                p.ui.open_search(1400);
                p.save(1400, Some("reversed"))?;
                p.frames(1420, 1640)?;
                assert_eq!(p.ui.open_task_count(), 13);
            }
            "home-drop" => {
                for (at, cancel) in [(1000, true), (1600, false)] {
                    let icon = p.ui.open_task_placements(at).next().unwrap().icon;
                    let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
                    p.ui.pointer(x, y, Phase::Down, &p.shell, at);
                    p.ui.pointer(x, y + 24, Phase::Move, &p.shell, at + 20);
                    p.frames(at + 20, at + 100)?;
                    let target = p.ui.launcher_layout(at + 100).communication;
                    let (tx, ty) = (target.x + target.w / 2, target.y + target.h / 2);
                    p.ui.pointer(tx, ty, Phase::Move, &p.shell, at + 100);
                    p.frames(at + 100, at + 200)?;
                    let effect = p.ui.pointer(
                        tx,
                        ty,
                        if cancel { Phase::Cancel } else { Phase::Up },
                        &p.shell,
                        at + 220,
                    );
                    assert_eq!(effect.is_some(), !cancel);
                    p.save(at + 220, Some(if cancel { "reversed" } else { "middle" }))?;
                    p.frames(at + 220, at + 520)?;
                }
                p.save(2160, Some("end"))?;
                assert_eq!(p.ui.open_task_count(), 12);
            }
            "home-reflow" => {
                while p.ui.open_task_count() > 7 {
                    let id = p.ui.open_task_app(p.ui.open_task_count() - 1).unwrap();
                    p.ui.activate(Action::CloseTask(id), 500);
                }
                p.still("home-reflow-before", 800)?;
                p.save(800, Some("begin"))?;
                let icon = p.ui.open_task_placements(900).last().unwrap().icon;
                let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
                let target = p.ui.launcher_layout(900).communication;
                let (tx, ty) = (target.x + target.w / 2, target.y + target.h / 2);
                p.ui.pointer(x, y, Phase::Down, &p.shell, 900);
                p.ui.pointer(x, y + 24, Phase::Move, &p.shell, 1000);
                p.ui.pointer(tx, ty, Phase::Move, &p.shell, 1040);
                assert!(matches!(
                    p.ui.pointer(tx, ty, Phase::Up, &p.shell, 1080),
                    Some(Effect::Task(TaskIntent::Close(_)))
                ));
                assert_eq!(p.ui.open_task_count(), 6);
                p.save(1080, None)?;
                p.ui.pointer(400, 500, Phase::Down, &p.shell, 1100);
                for i in 1..=10 {
                    let now = 1100 + i as u64 * 20;
                    p.ui.pointer(400 - 32 * i, 500, Phase::Move, &p.shell, now);
                    p.save(now, None)?;
                }
                p.ui.pointer(80, 500, Phase::Up, &p.shell, 1320);
                p.frames(1320, 1640)?;
                p.still("home-reflow-after", 1700)?;
                assert_eq!(p.ui.screen(), Screen::Applications);
            }
            "shelf" => {
                let category = gen_ui::library_layout::section(p.ui.desktop().orbit(), 0).unwrap();
                let y = (0..p.ui.library_item_count())
                    .filter_map(|i| p.ui.library_placement(i, 900))
                    .find(|r| r.category == Some(category) && r.icon.h != 36)
                    .unwrap()
                    .icon
                    .y
                    + 26;
                p.ui.pointer(350, y, Phase::Down, &p.shell, 1000);
                for (x, at) in [(315, 1020), (280, 1040)] {
                    p.ui.pointer(x, y, Phase::Move, &p.shell, at);
                    p.save(at, None)?;
                }
                p.ui.pointer(250, y, Phase::Up, &p.shell, 1060);
                p.frames(1060, 1420)?;
                p.save(1500, Some("end"))?;
                let first = p.ui.library_placement(0, 1500).unwrap().icon;
                p.hold(first, 1600);
                p.save(2200, Some("editing"))?;
            }
            "communication" => {
                p.action(Action::Communication(Tab::Calls), 1000);
                p.frames(1000, 1240)?;
                assert_eq!(p.ui.modal(), Some(Modal::Communication));
                p.ui.close(1280);
                p.frames(1280, 1380)?;
                p.action(Action::Communication(Tab::Calls), 1400);
                p.save(1400, Some("reversed"))?;
                p.frames(1420, 1640)?;
                assert_eq!(p.ui.modal(), Some(Modal::Communication));
            }
            "communication-content" => {
                use gen_app_contract::communication::{CallFilter, CallsPage, Route};
                // Native dialer, interrupted sibling transitions and top-level
                // tabs share the same retained composition, without services.
                p.action(
                    Action::CommunicationRoute(Route::Calls(CallsPage::History(CallFilter::All))),
                    1000,
                );
                p.frames(1000, 1100)?;
                p.action(
                    Action::CommunicationRoute(Route::Calls(CallsPage::Voicemail)),
                    1120,
                );
                p.frames(1120, 1240)?;
                p.action(
                    Action::CommunicationRoute(Route::Calls(CallsPage::History(
                        CallFilter::Missed,
                    ))),
                    1260,
                );
                p.frames(1260, 1500)?;
                p.action(Action::Communication(Tab::Contacts), 1540);
                p.frames(1540, 1780)?;
                p.action(Action::Communication(Tab::Messages), 1820);
                p.frames(1820, 2060)?;
                p.action(Action::Communication(Tab::Calls), 2100);
                p.frames(2100, 2340)?;
                assert_eq!(p.ui.modal(), Some(Modal::Communication));
            }
            "search" => {
                let level = p.ui.radial_level();
                p.ui.open_search(1000);
                p.action(Action::Character('n'), 1000);
                p.frames(1000, 1240)?;
                p.action(Action::CloseSearch, 1280);
                p.frames(1280, 1380)?;
                p.ui.open_search(1400);
                p.save(1400, Some("reversed"))?;
                p.frames(1420, 1640)?;
                assert_eq!(p.ui.radial_level(), level);
                assert!(p.ui.search_active() && p.ui.keyboard().focused());
            }
            _ => unreachable!(),
        }
    }
    fs::write(
        dir.join("continuity-fixtures.json"),
        format!(
            "{{\"schema\":1,\"trace_contract\":\"continuity-v1\",\"synthetic_only\":true,\"utc_seconds\":{CLOCK},\"battery_percent\":{BATTERY},\"rail_tasks\":13,\"contact_capacity\":8,\"sample_ms\":20,\"hardware_measured\":false,\"stages\":[\"begin\",\"middle\",\"end\",\"reversed\"]}}\n"
        ),
    )?;
    adaptive_stills(dir, renderer, pixels)
}

fn adaptive_stills(dir: &Path, renderer: &mut Renderer<'_>, pixels: &mut [u32]) -> io::Result<()> {
    use gen_app_contract::communication::{CallsPage, Route};
    use gen_desktop::{
        Handedness,
        data::Field,
        widgets::{Plan, Widget},
    };
    use gen_hal::KeyCode;
    use gen_system::{
        credential::Method,
        setup::{BootPhase, Projection as SystemProjection, Settings},
    };

    for name in [
        "home",
        "controls",
        "apps-edit",
        "widgets-edit",
        "contacts",
        "phone",
        "search",
        "preferences",
        "settings",
        "data-sharing",
        "home-left",
        "controls-left",
    ] {
        let (shell, mut ui) = fixture("");
        let mut desktop = Desktop::new();
        let catalogue: Vec<_> = shell.applications().records().map(|r| r.id).collect();
        desktop.reconcile_library(&catalogue);
        let folder = desktop.group_favorite(AppId::Notes, "Création").unwrap();
        desktop
            .place_shortcut(Item::App(AppId::Camera), Some(folder))
            .unwrap();
        desktop.create_category(None, "Communication").unwrap();
        for app in [AppId::Contacts, AppId::Phone, AppId::Messages] {
            desktop
                .reorder_library(Item::App(app), None, desktop.orbit().count(None))
                .unwrap();
        }
        let mut widgets = [None; gen_desktop::widgets::CAPACITY];
        for (i, field) in [
            Field::Uptime,
            Field::Accesses,
            Field::Decisions,
            Field::NoteCount,
        ]
        .into_iter()
        .enumerate()
        {
            widgets[i] = Some(Widget::new(field, i as u8));
        }
        desktop
            .apply_widget_plan(Plan {
                version: 1,
                items: widgets,
            })
            .unwrap();
        if name.ends_with("-left") {
            desktop.set_handedness(Handedness::Left);
        }
        let mut bytes = [0; MAX_BYTES];
        let n = desktop.encode_preferences(&mut bytes, false, false);
        ui.restore_preferences(&bytes[..n]).unwrap();
        let mut p = Preview {
            dir,
            part: "adaptive",
            renderer,
            pixels,
            shell,
            ui,
            index: 0,
        };
        match name {
            "controls" | "controls-left" => p.ui.open(Modal::Controls, 1000),
            "apps-edit" => {
                p.ui.navigate(Screen::Applications, 1000);
                p.renderer.render(p.pixels, &mut p.ui, &p.shell, 1400);
                let r =
                    p.ui.library_placement(0, 1400)
                        .expect("fixture library entry")
                        .target;
                p.hold(r, 1500);
            }
            "widgets-edit" => {
                p.ui.navigate(Screen::Widgets, 1000);
                p.renderer.render(p.pixels, &mut p.ui, &p.shell, 1400);
                let r = p.ui.widget_rect(0, 1400).expect("fixture widget");
                p.hold(r, 1500);
            }
            "contacts" => p.action(Action::CommunicationRoute(Route::Contacts), 1000),
            "phone" => p.action(
                Action::CommunicationRoute(Route::Calls(CallsPage::Dialer)),
                1000,
            ),
            "search" => {
                p.ui.navigate(Screen::Applications, 100);
                p.ui.activate(Action::Folder(folder), 400);
                p.ui.open_search(1000);
                for c in "notes".chars() {
                    p.ui.key(KeyCode::Character(c), 1300);
                }
                assert_eq!(p.ui.radial_level(), Some(folder));
                assert!(p.ui.search_active());
            }
            "preferences" => p.ui.navigate(
                Screen::Setting(gen_ui::settings::SettingsPage::Display),
                1000,
            ),
            "settings" => p.ui.navigate(Screen::Settings, 1000),
            "data-sharing" => {
                p.ui.navigate(
                    Screen::Setting(gen_ui::settings::SettingsPage::WidgetData),
                    1000,
                );
            }
            _ => {}
        }
        p.still(name, 2300)?;
    }
    for (name, method) in [
        ("pattern", Method::Pattern),
        ("pin", Method::Pin),
        ("phrase", Method::Passphrase),
    ] {
        let (shell, mut ui) = fixture("");
        ui.system_projection(
            SystemProjection {
                phase: BootPhase::Locked,
                method,
                settings: Settings::DEFAULT,
                ..SystemProjection::LOADING
            },
            100,
        );
        let mut p = Preview {
            dir,
            part: "lock",
            renderer,
            pixels,
            shell,
            ui,
            index: 0,
        };
        p.still(&format!("lock-{name}-begin"), 800)?;
        p.ui.key(KeyCode::Enter, 1000);
        p.still(&format!("lock-{name}-middle"), 1120)?;
        p.still(&format!("lock-{name}-end"), 1240)?;
        p.ui.key(KeyCode::Escape, 1300);
        p.still(&format!("lock-{name}-return"), 1420)?;
    }
    // One synthetic PIN passes the ordinary submit/extraction boundary before
    // the fixture supplies the trusted success event. No credential is captured.
    let (shell, mut ui) = fixture("");
    ui.system_projection(
        SystemProjection {
            phase: BootPhase::Locked,
            method: Method::Pin,
            settings: Settings::DEFAULT,
            ..SystemProjection::LOADING
        },
        100,
    );
    ui.key(KeyCode::Enter, 1000);
    for c in "12345678".chars() {
        ui.key(KeyCode::Character(c), 1300);
    }
    assert_eq!(ui.key(KeyCode::Enter, 1400), Some(Effect::Unlock));
    let mut secret = [0; 128];
    assert_eq!(ui.take_secret(&mut secret), 8);
    secret.fill(0);
    let mut p = Preview {
        dir,
        part: "lock",
        renderer,
        pixels,
        shell,
        ui,
        index: 0,
    };
    p.ui.session_opened(1500);
    p.still("lock-success-middle", 1580)?;
    p.still("lock-success-end", 1740)?;
    fs::write(
        dir.join("adaptive-fixtures.json"),
        format!(
            "{{\"schema\":1,\"synthetic_only\":true,\"utc_seconds\":{CLOCK},\"battery_percent\":{BATTERY},\"lock_methods\":[\"pattern\",\"pin\",\"phrase\"],\"lock_motion_ms\":240,\"hardware_measured\":false}}\n"
        ),
    )
}

/// Focused, synthetic review of live task closure, edit motion and customization.
/// No personal vault, private thumbnails or external service is accessed.
/// Focused, disposable fixtures for the shared gesture composition. A small
/// set of frames is sufficient to compare starts, reversals and destinations.
pub fn export_supervision(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
) -> io::Result<()> {
    export_coherence(dir, renderer, pixels)?;
    use gen_desktop::{
        data::Field,
        widgets::{CAPACITY, Plan, VERSION, Widget},
    };
    let (shell, mut ui) = fixture("rail");
    let mut bytes = [0; MAX_BYTES];
    let n = ui.encode_preferences(&mut bytes);
    let mut desktop = Desktop::decode_preferences(&bytes[..n]).unwrap().0;
    let category = desktop.create_category(None, "Création").unwrap();
    for i in 160..168u8 {
        desktop.place_in_category(AppId([i; 32]), category).unwrap();
    }
    let grouped = desktop
        .orbit()
        .grouped(AppId([160; 32]), Item::App(AppId([161; 32])))
        .unwrap();
    desktop.apply_library(grouped).unwrap();
    let group = desktop
        .orbit()
        .children(None)
        .unwrap()
        .iter()
        .flatten()
        .find_map(|i| match i {
            Item::Folder(id) => Some(*id),
            _ => None,
        })
        .unwrap();
    let tools = desktop.create_category(None, "Outils").unwrap();
    for id in [AppId::Settings, AppId::Camera, AppId::Notes, AppId::Atlas] {
        desktop.place_in_category(id, tools).unwrap();
    }
    let mut plan = Plan {
        version: VERSION,
        items: [None; CAPACITY],
    };
    for (i, field) in [
        Field::Uptime,
        Field::Decisions,
        Field::Uptime,
        Field::Decisions,
    ]
    .into_iter()
    .enumerate()
    {
        plan.items[i] = Some(Widget::new(field, i as u8));
    }
    for (slot, cell, span, height, stack) in [
        (4, 4, 2, 2, 5),
        (5, 4, 2, 2, 5),
        (6, 6, 2, 1, 0),
        (7, 12, 4, 2, 0),
    ] {
        let mut w = Widget::new(
            if slot % 2 == 0 {
                Field::Uptime
            } else {
                Field::Decisions
            },
            cell,
        );
        w.span = span;
        w.height = height;
        w.stack = stack;
        plan.items[slot] = Some(w);
    }
    for (i, w) in plan.items.iter_mut().enumerate() {
        if let Some(w) = w {
            for word in if i % 2 == 0 {
                ["système", "temps"]
            } else {
                ["sécurité", "journal"]
            } {
                w.tags.add(word).unwrap();
            }
        }
    }
    desktop.apply_widget_plan(plan).unwrap();
    let n = desktop.encode_preferences(&mut bytes, false, false);
    ui.restore_preferences(&bytes[..n]).unwrap();
    ui.navigate(Screen::Applications, 500);
    let mut p = Preview {
        dir,
        part: "supervision",
        renderer,
        pixels,
        shell,
        ui,
        index: 0,
    };
    p.still("catalogue", 900)?;
    p.ui.activate(Action::ToggleLibraryExpanded, 1000);
    p.still("catalogue-expanding", 1080)?;
    p.still("catalogue-expanded", 1300)?;
    p.ui.activate(Action::ToggleLibraryExpanded, 1400);
    p.still("catalogue-collapsed", 1700)?;
    p.ui.activate(Action::Folder(group), 1800);
    p.still("group-opening", 1870)?;
    p.still("group", 2100)?;
    p.ui.close(2200);
    p.still("group-closing", 2280)?;
    p.still("group-closed", 2500)?;
    p.hold(p.ui.library_placement(0, 2600).unwrap().icon, 2600);
    p.still("catalogue-edit", 3300)?;
    p.ui.activate(Action::Orbit(gen_ui::OrbitAction::Done), 3400);
    p.ui.navigate(Screen::Widgets, 3500);
    p.still("supervision", 3900)?;
    let r = p.ui.widget_rect(4, 3900).unwrap();
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    p.ui.pointer(x, y, Phase::Down, &p.shell, 4000);
    p.ui.pointer(x - 65, y, Phase::Move, &p.shell, 4050);
    p.still("stack-drag", 4050)?;
    p.ui.pointer(x - 65, y, Phase::Up, &p.shell, 4100);
    p.still("stack-settle", 4170)?;
    p.still("stack-settled", 4400)?;
    p.hold(p.ui.widget_rect(0, 4500).unwrap(), 4500);
    p.still("supervision-edit", 5200)?;
    p.part = "widget-resize";
    p.index = 0;
    p.save(5300, None)?;
    let handle = p.ui.widget_resize_handle(0, 5300).unwrap();
    let (x, y) = (handle.x + handle.w / 2, handle.y + handle.h / 2);
    let step = p.ui.launcher_layout(5300).widget_step();
    p.ui.pointer(x, y, Phase::Down, &p.shell, 5320);
    for i in 1..=10 {
        let now = 5320 + i as u64 * 20;
        p.ui.pointer(
            x + 3 * step * i / 10,
            y + step * i / 10,
            Phase::Move,
            &p.shell,
            now,
        );
        p.save(now, None)?;
    }
    p.ui.pointer(x + 3 * step, y + step, Phase::Up, &p.shell, 5540);
    p.frames(5540, 5780)?;
    assert_eq!(p.ui.desktop().widgets().items()[0].unwrap().span, 4);
    p.still("supervision-resized", 5900)?;
    p.ui.activate(Action::EditWidget(0), 6200);
    p.still("supervision-editor", 6500)?;
    p.part = "widget-tags";
    p.index = 0;
    p.ui.activate(Action::EditWidgetTags, 6600);
    p.frames(6600, 6840)?;
    p.still("widget-tags-editor", 6900)?;
    for c in "sé".chars() {
        p.action(Action::Character(c), 7000);
    }
    p.still("widget-tags-completion", 7120)?;
    if let Some((_, action)) =
        p.ui.widget_tag_choice(0, gen_ui::search_layout::TagScope::Editor)
    {
        p.action(action, 7200);
    }
    p.frames(7200, 7440)?;
    p.still("widget-tags-selected", 7500)?;
    p.action(Action::FinishWidgetTags, 7600);
    p.still("widget-tags-closing", 7600)?;
    p.frames(7600, 7840)?;
    p.ui.close(7900);
    p.still("widget-tags-board", 8200)?;
    p.part = "widget-tag-search";
    p.index = 0;
    p.ui.open_search(8300);
    p.frames(8300, 8540)?;
    p.still("widget-tag-search-empty", 8600)?;
    for c in "séc".chars() {
        p.action(Action::Character(c), 8620);
    }
    p.still("widget-tag-search-prefix", 8700)?;
    let (_, action) =
        p.ui.widget_tag_choice(0, gen_ui::search_layout::TagScope::Search)
            .unwrap();
    p.action(action, 8750);
    p.frames(8760, 9000)?;
    p.still("widget-tag-search-filtered", 9100)?;
    p.ui.key(gen_hal::KeyCode::Enter, 9200);
    p.frames(9200, 9440)?;
    p.still("widget-tag-search-results", 9500)?;
    p.part = "widget-tag-cover";
    p.index = 0;
    p.ui.activate(Action::EditWidget(0), 9700);
    p.still("widget-tags-parent", 10000)?;
    p.action(Action::EditWidgetTags, 10100);
    p.frames(10100, 10340)?;
    p.action(Action::Character('p'), 10400);
    p.still("widget-tags-before-controls", 10500)?;
    p.ui.open(Modal::Controls, 10600);
    p.frames(10600, 10840)?;
    p.still("widget-tags-under-controls", 10900)?;
    p.ui.close(11000);
    p.frames(11000, 11240)?;
    p.still("widget-tags-after-controls", 11400)?;
    assert_eq!(p.ui.query().as_str(), "p");
    p.action(Action::FinishWidgetTags, 11500);
    p.frames(11500, 11740)?;
    p.ui.close(11800);
    p.frames(11800, 12040)?;
    assert!(p.ui.search_active());
    p.still("widget-search-before-controls", 12200)?;
    p.ui.open(Modal::Controls, 12300);
    p.frames(12300, 12540)?;
    p.still("widget-search-under-controls", 12600)?;
    p.ui.close(12700);
    p.frames(12700, 12940)?;
    p.still("widget-search-after-controls", 13100)
}

fn export_coherence(dir: &Path, renderer: &mut Renderer<'_>, pixels: &mut [u32]) -> io::Result<()> {
    let (shell, mut ui) = fixture("catalogue");
    let mut desktop = Desktop::new();
    desktop.create_category(None, "Création").unwrap();
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    ui.restore_preferences(&bytes[..n]).unwrap();
    ui.navigate(Screen::Applications, 100);
    let mut p = Preview {
        dir,
        part: "coherence",
        renderer,
        pixels,
        shell,
        ui,
        index: 0,
    };
    p.still("short-catalogue", 500)?;
    p.hold(p.ui.library_placement(0, 600).unwrap().icon, 600);
    p.still("short-catalogue-edit", 1200)?;
    p.action(Action::Handedness(gen_desktop::Handedness::Left), 1300);
    p.still("short-catalogue-left", 1600)?;
    p.action(Action::Orbit(gen_ui::OrbitAction::Done), 1700);
    p.action(Action::Handedness(gen_desktop::Handedness::Right), 1800);
    for (i, tab) in Tab::ALL.into_iter().enumerate() {
        let now = 2000 + i as u64 * 1000;
        p.action(Action::Launch(tab.application()), now);
        p.still(&format!("shortcut-{}", i), now + 500)?;
        p.action(Action::DismissCommunication, now + 600);
        p.still(&format!("shortcut-return-{}", i), now + 950)?;
    }
    p.ui.open(gen_ui::Modal::Controls, 5500);
    p.still("privacy-taller", 6000)
}

pub fn export_flow(dir: &Path, renderer: &mut Renderer<'_>, pixels: &mut [u32]) -> io::Result<()> {
    use gen_app_contract::communication::{CallFilter, CallsPage, ContactId, Route};
    let (shell, ui) = fixture("rail");
    let mut p = Preview {
        dir,
        part: "flow",
        renderer,
        pixels,
        shell,
        ui,
        index: 0,
    };
    p.still("flow-tasks-many", 800)?;
    for i in 1..13u8 {
        p.ui.activate(Action::CloseTask(AppId([160 + i; 32])), 900);
    }
    p.still("flow-tasks-one", 950)?;
    p.ui.pointer(200, 28, Phase::Down, &p.shell, 1000);
    let extent = gen_ui::HEIGHT as i32 - gen_ui::layout::HEADER_HEIGHT;
    for (i, phase) in [64, 256, 512, 768, 1024, 640, 1024].into_iter().enumerate() {
        let now = 1100 + i as u64 * 100;
        p.ui.pointer(200, 28 + extent * phase / 1024, Phase::Move, &p.shell, now);
        p.still(&format!("flow-controls-{i}"), now)?;
    }
    p.ui.pointer(200, 28 + extent, Phase::Up, &p.shell, 1900);
    p.still("flow-controls-final", 2300)?;
    p.ui.close(2400);
    p.still("flow-controls-closed", 2800)?;
    let y = gen_ui::HEIGHT as i32 - 24;
    p.ui.pointer(24, y, Phase::Down, &p.shell, 3000);
    for (i, phase) in [128, 384, 640, 896, 1024, 700, 1024]
        .into_iter()
        .enumerate()
    {
        let now = 3100 + i as u64 * 100;
        let effect =
            p.ui.pointer(24, y - extent * phase / 1024, Phase::Move, &p.shell, now);
        p.complete(effect, now);
        p.still(&format!("flow-communication-{i}"), now)?;
    }
    p.ui.pointer(24, y - extent, Phase::Up, &p.shell, 3900);
    p.still("flow-contacts", 4300)?;
    for (i, (name, route)) in [
        (
            "contact-details",
            Route::Contact(ContactId::new(1).unwrap()),
        ),
        ("messages", Route::Messages),
        ("composer", Route::ComposeMessage),
        ("dialer", Route::Calls(CallsPage::Dialer)),
        ("history", Route::Calls(CallsPage::History(CallFilter::All))),
        ("voicemail", Route::Calls(CallsPage::Voicemail)),
        ("contacts-edit", Route::ManageContacts),
    ]
    .into_iter()
    .enumerate()
    {
        let now = 4500 + i as u64 * 500;
        p.action(Action::CommunicationRoute(route), now);
        p.still(&format!("flow-{name}-transition"), now + 100)?;
        p.still(&format!("flow-{name}"), now + 350)?;
    }
    Ok(())
}

pub fn export_polish(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
) -> io::Result<()> {
    for part in ["tasks-close", "widgets-float", "apps-float"] {
        let (shell, ui) = fixture(if part == "tasks-close" { "rail" } else { part });
        let mut p = Preview {
            dir,
            part,
            renderer,
            pixels,
            shell,
            ui,
            index: 0,
        };
        if part == "tasks-close" {
            p.still("home-strip", 800)?;
            let app = p.ui.open_task_placements(900).next().unwrap();
            let x = app.icon.x + app.icon.w / 2;
            let y = app.icon.y + app.icon.h / 2;
            let target = p.ui.launcher_layout(900).communication;
            p.ui.pointer(x, y, Phase::Down, &p.shell, 1000);
            p.ui.pointer(x, y + 26, Phase::Move, &p.shell, 1040);
            p.ui.pointer(
                target.x + target.w / 2,
                target.y + target.h / 2,
                Phase::Move,
                &p.shell,
                1080,
            );
            p.frames(1080, 1240)?;
            p.ui.pointer(
                target.x + target.w / 2,
                target.y + target.h / 2,
                Phase::Up,
                &p.shell,
                1260,
            );
            p.frames(1260, 1600)?;
            assert_eq!(p.ui.open_task_count(), 12);
        } else {
            let widgets = part == "widgets-float";
            p.ui.navigate(
                if widgets {
                    Screen::Widgets
                } else {
                    Screen::Applications
                },
                100,
            );
            p.renderer.render(p.pixels, &mut p.ui, &p.shell, 800);
            let r = if widgets {
                p.ui.widget_rect(0, 800).unwrap()
            } else {
                p.ui.library_placement(0, 800).unwrap().target
            };
            p.hold(r, 1000);
            p.frames(1520, 3440)?;
            if widgets {
                p.still("dashboard-edit", 3500)?;
                p.action(Action::EditWidget(0), 3600);
                p.still("widget-editor", 4000)?;
                p.action(
                    Action::SetWidgetAccent(gen_desktop::widgets::Accent::Amber),
                    4100,
                );
                p.action(
                    Action::SetWidgetStyle(gen_desktop::widgets::Presentation::Gauge),
                    4100,
                );
                p.still("widget-editor-amber", 4400)?;
                p.action(Action::EditWidget(1), 4500);
                p.action(Action::RemoveWidget, 4510);
                p.action(Action::EditWidget(0), 4800);
                p.action(Action::SetWidgetSpan(2), 4800);
                p.still("widget-editor-wide", 5200)?;
            }
        }
    }
    Ok(())
}
