//! Gesture arbitration and presentation. Desktop preferences are separate domain
//! objects; security changes remain typed intents applied only by the supervisor.
use crate::{
    keyboard::{Edit, Keyboard},
    layout,
    theme::TRANSITION_MS,
};
use gen_desktop::{
    Desktop,
    account::Profile,
    catalog::{AppId, Control},
    data::Field,
    search::{Query, Session as SearchSession},
    widgets::{Accent, Presentation},
};
use gen_hal::status::DeviceStatus;
use gen_policy::{App, Mode, Resource};
use gen_shell::{Key, Shell};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Screen {
    DeviceInfo,
    DeviceSettings,
    Widgets,
    Home,
    Applications,
    Settings,
    Setting(crate::settings::SettingsPage),
    Privacy,
    Activity,
}
impl Screen {
    pub fn index(self) -> Option<i32> {
        match self {
            Self::Widgets => Some(0),
            Self::Home => Some(1),
            Self::Applications => Some(2),
            _ => None,
        }
    }
    pub fn adjacent(self, delta: i32) -> Option<Self> {
        match self.index()? + delta {
            0 => Some(Self::Widgets),
            1 => Some(Self::Home),
            2 => Some(Self::Applications),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Modal {
    Notifications,
    Communication,
    Preferences,
    Controls,
    AppMenu(AppId),
    OrbitEditor,
    WidgetEditor(Option<usize>),
    Account,
    DataSharing,
    Unavailable(AppId),
    Unlock,
    InstalledApps,
    ConfirmUninstall(AppId),
    Application(AppId),
    Store,
    PackageReview,
    AppFields(AppId),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    AssistantIntent(assistant_intent::Control),
    ProjectReviewDecision(u64, u64, bool),
    ProjectCredential(project_credentials::Control),
    TerminalStartup,
    ToggleKeyboard,
    Desktop(desktop_shell::DesktopAction),
    DesktopSettingsBack,
    AssistantConfigure(gen_system::assistant::Preferences),
    CallExpand,
    CallMinimize,
    CallControl(
        gen_app_contract::telephony::CallId,
        gen_app_contract::telephony::CallAction,
    ),
    Notification(gen_app_contract::notifications::Token),
    NotificationControl(notifications::Control),
    NotificationManage(gen_app_contract::notifications::management::Command),
    KeyPortfolio(key_portfolio::Control),
    Connectivity(crate::connectivity::Control),
    SettingsFocus,
    SettingsClear,
    SettingsResult(usize),
    SettingsSlider(crate::settings::Slider, u8),
    SystemPreference(crate::settings::SystemPreference),
    Communication(gen_app_contract::communication::Tab),
    CommunicationRoute(gen_app_contract::communication::Route),
    CommunicationHistoryPage(bool),
    CommunicationMms(gen_app_contract::communication::MmsCommand),
    DismissCommunication,
    CommunicationFavorite(u64, bool),
    CommunicationPrepare(
        gen_app_contract::communication::ContactId,
        gen_app_contract::communication::ComposeTarget,
    ),
    CommunicationContact(u64),
    SearchSelection(crate::search_layout::Selection),
    CloseSearch,
    Integrations(AppId),
    PowerMenu,
    PowerChoose(gen_system::power::Action),
    PowerConfirm,
    PowerCancel,
    AutoLock,
    GraphicsMode(gen_system::graphics::Mode),
    SystemSettings,
    SystemSecurity,
    Home,
    CenterHome,
    ResumeTask(AppId),
    CloseTask(AppId),
    CloseTasks,
    Navigate(Screen),
    InspectApp(AppId),
    InspectPermission(AppId, Resource),
    PrivacySystem,
    AppRule {
        id: AppId,
        resource: Resource,
        mode: Mode,
        seconds: u64,
    },
    Preferences,
    Close,
    Run(App),
    Kill {
        resource: Resource,
        enabled: bool,
    },
    Lock(bool),
    Emergency,
    Duration(u64),
    ReducedMotion,
    NavigationAnimation(crate::navigation::Animation),
    Handedness(gen_desktop::Handedness),
    Contrast,
    Refraction(u8),
    RefractionSlider(u8),
    AppearanceTheme(gen_desktop::appearance::Theme),
    AppearanceColor(gen_desktop::appearance::ColorTarget),
    GlassTintAutomatic,
    ResetGlass,
    Key(Key),
    Control(Control),
    Launch(AppId),
    Favorite(AppId),
    Radial,
    Folder(gen_desktop::orbit::FolderId),
    Orbit(orbit::OrbitAction),
    Search,
    SearchMode(gen_desktop::search::Mode),
    SearchSuggestion(usize),
    Open(Modal),
    Character(char),
    Erase,
    FocusSearch(i32),
    HideKeyboard,
    FocusUnlock,
    ExternalSearch,
    Pin(Control, usize),
    Unpin(Control),
    Brightness(u8),
    AddWidget(Field),
    EditWidget(usize),
    EditWidgetTags,
    FocusWidgetTag(i32),
    AddWidgetTag,
    RemoveWidgetTag(crate::search_layout::TagSelection),
    FinishWidgetTags,
    SelectWidgetTag(crate::search_layout::TagSelection),
    ResizeWidget(usize),
    RemoveWidgetAt(usize),
    MoveWidget(usize, u8),
    SetWidgetAccent(gen_desktop::widgets::Accent),
    SetWidgetStyle(gen_desktop::widgets::Presentation),
    ToggleLibraryExpanded,
    SetWidgetSpan(u8),
    SetWidgetSize(u8, u8),
    UnstackWidget,
    WidgetAccent,
    WidgetStyle,
    WidgetSpan,
    RemoveWidget,
    Grant(Field, bool),
    Profile(Profile),
    Connect,
    Unlock,
    Uninstall(AppId),
    UninstallProject(AppId, bool),
    ProjectConnections(project_connections::Control),
    StorePrevious,
    AppEvent(AppId, gen_app_contract::scene::AppEvent),
    FocusApplication(u16),
    Store(gen_app_contract::store::Intent),
}
/// Only these effects cross the trusted host/kernel boundary. Adding a new
/// effect requires an explicit supervisor handler; UI-only actions never escape.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    AssistantIntent(gen_system::assistant::intent::Request),
    ProjectReviewDecision(u64, u64, bool),
    ProjectCredential(gen_app_contract::project_credentials::Command),
    Assistant(gen_system::assistant::Request),
    CallAction(crate::calls::Request),
    RefreshNotifications {
        epoch: u64,
    },
    Notification(gen_app_contract::notifications::Token),
    NotificationManage(gen_app_contract::notifications::management::Request),
    KeyPortfolio(gen_app_contract::key_portfolio::Request),
    Connectivity(crate::connectivity::Request),
    Communication(gen_app_contract::communication::Request),
    Action(gen_app_contract::actions::Command),
    Power(gen_system::power::Request),
    System(gen_system::setup::Command),
    Task(gen_app_contract::tasks::TaskIntent),
    AppRule {
        id: AppId,
        resource: Resource,
        mode: Mode,
        seconds: u64,
    },
    Run(App),
    Kill {
        resource: Resource,
        enabled: bool,
    },
    Lock(bool),
    Emergency,
    Key(Key),
    Control(Control),
    Grant(Field, bool),
    Connect,
    ExternalSearch(gen_desktop::search::RequestId),
    Unlock,
    Uninstall(AppId),
    UninstallProject {
        id: AppId,
        artifact: [u8; 32],
        registry_revision: u64,
        erase_data: bool,
    },
    ProjectConnections(gen_app_contract::project_connections::Request),
    AppEvent(AppId, gen_app_contract::scene::AppEvent),
    Store(gen_app_contract::store::Intent),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DragItem {
    Control(Control),
    Widget(usize),
}
#[derive(Clone, Copy)]
pub struct Drag {
    pub item: DragItem,
    pub x: i32,
    pub y: i32,
}
#[derive(Clone, Copy)]
struct Press {
    /// Initial scalar for the captured slider, also retaining the legacy
    /// refraction underlay. Public metadata; no extra gesture storage.
    slider_origin: u8,
    action: Option<Action>,
    x: i32,
    y: i32,
    last_x: i32,
    last_y: i32,
    sampled: u64,
    observed_start: u64,
    velocity_x: i32,
    motion_x: motion::History,
    pan_origin: i32,
    resumed: bool,
    started: u64,
    moved: bool,
    axis: Axis,
    held: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Axis {
    Pending,
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct CatalogItem {
    pub version: u64,
    pub project: bool,
    pub viewport: Option<gen_app_contract::ViewportConstraints>,
    route_owner: native_routes::Owner,
    pub id: AppId,
    pub name: gen_app_contract::Text<48>,
    pub description: gen_app_contract::Text<96>,
    pub subject: Option<App>,
    pub available: bool,
    pub color: u32,
    pub permissions: gen_app_contract::Permissions,
    pub privacy_actions: bool,
    pub removable: bool,
    pub fields: u8,
}
pub struct UiState {
    pub(crate) terminal: terminal::Terminal,
    pub(crate) desktop_windows: desktop_windows::DesktopWindows,
    pub(crate) desktop_shell: desktop_shell::DesktopShell,
    pub(crate) system: setup::SetupUi,
    pub(crate) app_menu: Option<app_menu::AppMenu>,
    pub(crate) orbit_editor: Option<orbit::OrbitEditor>,
    pub(crate) library_edit: orbit::EditSession,
    navigation_interaction: Option<u64>,
    pub(crate) workspace: alloc::boxed::Box<workspace::Workspace>,
    open_tasks: open_tasks::OpenTasks,
    navigation: navigation::Navigation,
    pub(crate) route_motion: Option<crate::navigation::Motion>,
    list_scroll: scroll::Scroll,
    field_count: usize,
    audit_count: usize,
    pub(crate) store_pending: Option<gen_app_contract::store::Intent>,
    store_request_id: u64,
    pub(crate) privacy: privacy::PrivacyNavigation,
    pub(crate) app_input: gen_desktop::text::TextBuffer<96>,
    pub(crate) app_input_focus: Option<u16>,
    pending_app_event: Option<gen_app_contract::scene::AppEvent>,
    pub(crate) store: gen_app_contract::store::Catalogue,
    pub(crate) store_page: usize,
    pub(crate) store_busy: bool,
    pub(crate) package_review: Option<gen_app_contract::store::PackageReview>,
    pub(crate) store_selection: Option<usize>,
    pub(crate) secure_storage: bool,
    pub(crate) secret: gen_desktop::text::TextBuffer<128>,
    pub(crate) vectors: crate::vectors::View,
    pub(crate) app_scene: Option<gen_app_contract::scene::AppScene>,
    pub(crate) app_segments: application_segments::Segments,
    pub(crate) project_review: project_review::State,
    pub(crate) project_credentials: alloc::boxed::Box<project_credentials::State>,
    pub(crate) assistant_intent: alloc::boxed::Box<assistant_intent::State>,
    pub(crate) app_text: crate::application_cache::TextCache,
    pub(crate) app_stats: crate::ApplicationStats,
    app_damage: Option<crate::Rect>,
    pub(crate) catalog: [Option<CatalogItem>; gen_app_contract::APP_CAPACITY],
    catalog_integrations: [Option<alloc::sync::Arc<gen_app_contract::actions::Integration>>;
        gen_app_contract::APP_CAPACITY],
    catalog_revision: u64,
    pub(crate) desktop: Desktop,
    pub(crate) status: DeviceStatus,
    pub(crate) native_brightness: bool,
    input_observed: Option<u64>,
    composition_revision: u64,
    pub(crate) search: SearchSession,
    pub(crate) assistant: gen_system::assistant::Projection,
    pub(crate) assistant_ui: assistant::AssistantUi,
    pub(crate) local_search: search::LocalProjection,
    pub(crate) keyboard: Keyboard,
    pub(crate) device: device::DevicePresentation,
    pub(crate) power: power::PowerPresentation,
    pub(crate) screen: Screen,
    pub(crate) modal: Option<Modal>,
    pub(crate) closing: bool,
    pub(crate) duration: u64,
    pub(crate) reduced_motion: bool,
    pub(crate) motion_preference: bool,
    pub(crate) high_contrast: bool,
    pub(crate) revision: u64,
    pub(crate) motion_start: u64,
    pub(crate) motion_until: u64,
    pub(crate) toast_until: u64,
    pub(crate) toast: &'static str,
    pub(crate) launcher: launcher::Launcher,
    pub(crate) pager: pager::Pager,
    pub(crate) app_scroll: scroll::Scroll,
    pub(crate) widget_scroll: scroll::Scroll,
    widget_edit: widgets::WidgetEdit,
    widget_tags: Option<widget_tags::Editor>,
    widget_scrollbar_until: u64,
    widget_drag_tick: u64,
    pub(crate) drag: Option<Drag>,
    shade: shade::Shade,
    controls_source: Option<crate::launcher_space::LauncherLayout>,
    controls: controls::Controls,
    pub(crate) settings_ui: settings::SettingsUi,
    pub(crate) calls: calls::Calls,
    pub(crate) notifications: notifications::Notifications,
    pub(crate) key_portfolio: key_portfolio::Portfolio,
    pub(crate) connections: connectivity::Connections,
    pub(crate) communication: communication::Hub,
    press: Option<Press>,
    back_gesture: Option<back_gesture::BackGesture>,
    pub(crate) action_center: action_center::Center,
    pub(crate) native_routes: native_routes::Routes,
    dirty: bool,
    last_second: u64,
    pub(crate) last_frame: u64,
}
impl Default for UiState {
    fn default() -> Self {
        Self::new()
    }
}
impl UiState {
    pub fn new() -> Self {
        Self {
            desktop_windows: desktop_windows::DesktopWindows::new(),
            desktop_shell: desktop_shell::DesktopShell::new(),
            system: setup::SetupUi::new(),
            app_menu: None,
            orbit_editor: None,
            library_edit: orbit::EditSession::new(),
            workspace: alloc::boxed::Box::new(workspace::Workspace::new()),
            terminal: terminal::Terminal::new(),
            open_tasks: open_tasks::OpenTasks::new(),
            navigation_interaction: None,
            navigation: navigation::Navigation::new(),
            route_motion: None,
            list_scroll: scroll::Scroll::new(),
            field_count: 0,
            audit_count: 0,
            store_pending: None,
            store_request_id: 0,
            privacy: privacy::PrivacyNavigation::new(),
            app_input: gen_desktop::text::TextBuffer::new(),
            app_input_focus: None,
            pending_app_event: None,
            store: gen_app_contract::store::Catalogue {
                items: [None; gen_app_contract::store::PAGE_CAPACITY],
                next: None,
            },
            store_page: 0,
            store_busy: false,
            package_review: None,
            store_selection: None,
            secure_storage: false,
            secret: gen_desktop::text::TextBuffer::new(),
            vectors: crate::vectors::View::new(),
            app_scene: None,
            app_segments: application_segments::Segments::default(),
            project_review: project_review::State::new(),
            project_credentials: alloc::boxed::Box::new(project_credentials::State::new()),
            assistant_intent: alloc::boxed::Box::new(assistant_intent::State::new()),
            app_text: crate::application_cache::TextCache::new(),
            app_stats: crate::ApplicationStats::EMPTY,
            app_damage: None,
            catalog_integrations: [const { None }; gen_app_contract::APP_CAPACITY],
            catalog: {
                let mut items = [None; gen_app_contract::APP_CAPACITY];
                let mut i = 0;
                while i < AppId::ALL.len() {
                    let id = AppId::ALL[i];
                    items[i] = Some(CatalogItem {
                        version: 1,
                        project: false,
                        viewport: None,
                        route_owner: native_routes::Owner {
                            app: id,
                            artifact: [0; 32],
                            generation: 0,
                        },
                        id,
                        name: gen_app_contract::Text::literal(id.name()),
                        description: gen_app_contract::Text::literal(id.description()),
                        subject: id.subject(),
                        available: id.ready(),
                        color: 0x85cbb5,
                        permissions: match id.subject() {
                            Some(subject) => subject.builtin_permissions(),
                            None => gen_app_contract::Permissions::NONE,
                        },
                        privacy_actions: false,
                        removable: false,
                        fields: 0,
                    });
                    i += 1;
                }
                items
            },
            catalog_revision: u64::MAX,
            desktop: Desktop::new(),
            status: DeviceStatus {
                battery_percent: None,
                battery_estimated: false,
                battery_millivolts: None,
                external_power: None,
                cpu_frame: None,
                utc_seconds: None,
                clock_problem: None,
                clock_diagnostic: None,
            },
            native_brightness: false,
            input_observed: None,
            composition_revision: 0,
            search: SearchSession::new(),
            assistant: gen_system::assistant::Projection::UNAVAILABLE,
            assistant_ui: assistant::AssistantUi::new(),
            local_search: search::LocalProjection::new(),
            keyboard: Keyboard::new().with_auto_show(!layout::desktop::ENABLED),
            device: device::DevicePresentation::new(),
            power: power::PowerPresentation::new(),
            screen: Screen::Home,
            modal: None,
            closing: false,
            duration: 60,
            reduced_motion: false,
            motion_preference: false,
            high_contrast: false,
            revision: 0,
            motion_start: 0,
            motion_until: 0,
            toast_until: 0,
            toast: "",
            launcher: launcher::Launcher::new(),
            pager: pager::Pager::new(),
            app_scroll: scroll::Scroll::new(),
            widget_scroll: scroll::Scroll::new(),
            widget_edit: widgets::WidgetEdit::new(),
            widget_tags: None,
            widget_scrollbar_until: 0,
            widget_drag_tick: 0,
            drag: None,
            shade: shade::Shade::new(),
            controls_source: None,
            controls: controls::Controls::new(),
            settings_ui: settings::SettingsUi::new(),
            calls: calls::Calls::new(),
            notifications: notifications::Notifications::new(),
            key_portfolio: key_portfolio::Portfolio::new(),
            connections: connectivity::Connections::new(),
            communication: communication::Hub::new(),
            press: None,
            back_gesture: None,
            action_center: action_center::Center::new(),
            native_routes: native_routes::Routes::new(),
            dirty: true,
            last_second: u64::MAX,
            last_frame: 0,
        }
    }
    pub(crate) fn action_title(&self, id: AppId, action: u16) -> Option<&str> {
        let index = self
            .catalog
            .iter()
            .position(|item| item.is_some_and(|v| v.id == id))?;
        self.catalog_integrations[index]
            .as_ref()?
            .actions
            .iter()
            .find(|a| a.id == action)
            .map(|a| a.title.as_str())
    }
    pub(crate) fn application_icons(
        &self,
        id: AppId,
    ) -> Option<&gen_app_contract::icons::IconVariants> {
        let index = self
            .catalog
            .iter()
            .position(|item| item.is_some_and(|v| v.id == id))?;
        self.catalog_integrations[index].as_ref()?.icons.as_ref()
    }
    pub fn sync_applications(&mut self, shell: &Shell) {
        self.sync_search_metadata(shell);
        self.audit_count = shell.policy().audit().len();
        let manager = shell.applications();
        if self.catalog_revision == manager.revision() {
            return;
        }
        let lens = self.lens_capture();
        let lens_level = self.launcher.level;
        let mut catalog_changed = false;
        let mut count = 0;
        self.field_count = 0;
        for (i, r) in manager.records().enumerate() {
            let fields = r.manifest.fields.iter().flatten().count() as u8;
            self.field_count += fields as usize;
            let item = Some(CatalogItem {
                version: r.manifest.version,
                project: !r.builtin && r.manifest.abi == gen_app_contract::PROJECT_ABI_VERSION,
                viewport: r.manifest.target.map(|t| t.viewport),
                route_owner: native_routes::Owner {
                    app: r.id,
                    artifact: r.artifact,
                    generation: r.instance_generation,
                },
                id: r.id,
                name: r.manifest.name,
                description: r.manifest.description,
                subject: r.subject,
                available: r.available(),
                color: r.manifest.icon_color,
                permissions: r.manifest.permissions,
                privacy_actions: !r.builtin || r.manifest.fields.iter().any(Option::is_some),
                removable: !r.builtin,
                fields,
            });
            // Instance/cache ownership is not launcher geometry: a background
            // lifecycle update must not steal a horizontal page gesture.
            catalog_changed |= self.catalog[i].map(|old| CatalogItem {
                route_owner: native_routes::Owner {
                    app: r.id,
                    artifact: r.artifact,
                    generation: r.instance_generation,
                },
                ..old
            }) != item;
            catalog_changed |= self.catalog_integrations[i] != r.manifest.integration;
            self.catalog_integrations[i] = r.manifest.integration.clone();
            self.catalog[i] = item;
            count = i + 1;
        }
        for item in &mut self.catalog[count..] {
            catalog_changed |= item.is_some();
            *item = None;
        }
        self.catalog_integrations[count..].fill(None);
        self.catalog_revision = manager.revision();
        self.sync_tasks(shell);
        self.prune_project_review();
        self.prune_project_credentials();
        self.native_routes.prune(shell);
        self.reconcile_library();
        if !catalog_changed {
            // Foreground/suspension changes update trusted metadata, not touch
            // geometry. A service reply must not cancel a live page gesture.
            self.system_changed();
            return;
        }
        self.route_motion = None;
        self.navigation.prune(&self.catalog);
        if let Some(
            Modal::AppMenu(id)
            | Modal::AppFields(id)
            | Modal::ConfirmUninstall(id)
            | Modal::Application(id)
            | Modal::Unavailable(id),
        ) = self.modal
            && self.catalog_item(id).is_none()
        {
            if matches!(self.modal, Some(Modal::Application(_))) {
                if let Some(scene) = self.app_scene.as_mut() {
                    scene.clear();
                }
                self.app_scene = None;
                self.app_segments.clear();
                self.app_text.clear();
            }
            self.restore_parent(self.last_frame);
        }
        self.sync_privacy(shell);
        self.refresh_settings_search();
        self.list_scroll.stop(self.list_max());
        self.app_scroll.stop(if self.search_replaces_content() {
            self.search_scroll_max()
        } else {
            self.library_scroll_max(self.last_frame)
        });
        self.invalidate();
        // Catalogue entries can change during a press on this system-owned,
        // stationary control. Preserve only that identity, never application
        // or permission targets whose meaning may have changed.
        if self.screen == Screen::Home
            && self.modal.is_none()
            && !self.launcher.searching()
            && self.launcher.level == lens_level
            && !self.window_compositing()
        {
            self.press = lens;
        }
    }
    pub fn library_item_count(&self) -> usize {
        self.library_count_for(self.library_level())
    }
    pub fn library_item(&self, index: usize) -> Option<gen_desktop::orbit::Item> {
        self.library_placement(index, self.last_frame)
            .map(|p| p.item)
    }
    pub(crate) fn app_count(&self) -> usize {
        self.catalog.iter().flatten().count()
    }
    pub(crate) fn terminal_listed(&self) -> bool {
        self.catalog
            .iter()
            .flatten()
            .any(|r| r.id == AppId::Settings)
    }
    pub(crate) fn catalog_item(&self, id: AppId) -> Option<&CatalogItem> {
        if id == AppId::Terminal {
            return Some(&terminal::ITEM);
        }
        self.catalog.iter().flatten().find(|r| r.id == id)
    }
    pub(crate) fn app_label(&self, id: AppId) -> &str {
        if AppId::ALL.contains(&id) {
            return self.tr(id.name());
        }
        self.catalog_item(id)
            .map_or("Application", |r| r.name.as_str())
    }
    pub fn screen(&self) -> Screen {
        self.screen
    }
    pub fn desktop(&self) -> &Desktop {
        &self.desktop
    }
    pub fn preferences_revision(&self) -> (u64, bool, bool) {
        (
            self.desktop.revision(),
            self.motion_preference,
            self.high_contrast,
        )
    }
    pub fn encode_preferences(&self, out: &mut [u8; gen_desktop::preferences::MAX_BYTES]) -> usize {
        self.desktop
            .encode_preferences(out, self.motion_preference, self.high_contrast)
    }
    pub fn restore_preferences(&mut self, bytes: &[u8]) -> Result<(), gen_app_contract::AppError> {
        let (desktop, reduced, contrast) = Desktop::decode_preferences(bytes)?;
        if self.modal == Some(Modal::OrbitEditor) {
            self.restore_parent(self.last_frame);
        }
        self.orbit_editor = None;
        self.launcher.reset();
        self.terminal.startup = desktop.terminal_startup();
        self.desktop = desktop;
        // Reconcile with the supervisor's next catalogue, not the possibly
        // stale local projection present while preferences are restored.
        self.catalog_revision = u64::MAX;
        self.route_motion = None;
        self.motion_preference = reduced;
        self.reduced_motion =
            reduced || self.graphics_mode().minimal_motion() || self.energy_saver();
        self.high_contrast = contrast;
        self.invalidate();
        Ok(())
    }
    pub fn keyboard(&self) -> &Keyboard {
        &self.keyboard
    }
    pub fn query(&self) -> &Query {
        if let Some(editor) = self
            .widget_tags
            .as_ref()
            .filter(|_| self.widget_tags_editing())
        {
            &editor.draft
        } else {
            self.search.query()
        }
    }
    pub fn set_status(&mut self, status: DeviceStatus) {
        if self.status.battery_percent != status.battery_percent
            || self.status.battery_estimated != status.battery_estimated
            || self.status.clock_problem != status.clock_problem
            || self.status.clock_diagnostic != status.clock_diagnostic
            || (self.screen == Screen::DeviceInfo && self.status.cpu_frame != status.cpu_frame)
            || self.status.external_power != status.external_power
            || self
                .status
                .battery_millivolts
                .map(|v| (u32::from(v) + 5) / 10)
                != status.battery_millivolts.map(|v| (u32::from(v) + 5) / 10)
            || self.status.utc_seconds.map(|s| s / 60) != status.utc_seconds.map(|s| s / 60)
        {
            self.system_changed();
        }
        self.status = status;
    }
    /// Compositor capability, never an application permission or persisted
    /// preference. Physical illumination replaces the software dimming pass.
    pub fn set_native_brightness(&mut self, available: bool) {
        if self.native_brightness != available {
            self.native_brightness = available;
            self.system_changed();
        }
    }
    pub fn status(&self) -> DeviceStatus {
        self.status
    }
    /// Validated layout only. A plan cannot mutate consent or choose a route.
    /// Replacing the layout closes its obsolete editor; rejected proposals leave
    /// the current frame untouched.
    pub fn apply_widget_plan(
        &mut self,
        plan: gen_desktop::widgets::Plan,
    ) -> Result<(), gen_desktop::widgets::PlanError> {
        let before = self.desktop.revision();
        self.desktop.apply_widget_plan(plan)?;
        if self.desktop.revision() != before {
            if matches!(self.modal, Some(Modal::WidgetEditor(Some(_)))) {
                self.restore_parent(self.last_frame);
            }
            self.invalidate();
        }
        Ok(())
    }
    pub fn modal(&self) -> Option<Modal> {
        self.modal
    }
    pub fn interacting(&self) -> bool {
        if self.library_dragging() {
            return true;
        }
        (self.system.covered() && self.system.interacting())
            || self.menu_interacting()
            || self.open_tasks_interacting()
            || self.desktop_windows_interacting()
            || self.app_segments.capture.is_some()
            || self.app_segments.pending()
            || self.project_review.touch.is_some()
            || self.project_credentials.touch.is_some()
            || self.workspace.gesture.is_some()
            || self.back_gesture.is_some()
            || self.press.is_some()
            || self.drag.is_some()
            || self.keyboard.interacting()
    }
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }
    pub fn query_active(&self) -> bool {
        if self.session_covered() && self.device.screen != DeviceScreen::Challenge {
            return false;
        }
        self.terminal_focused()
            || self.search_active()
            || self.widget_tags_editing()
            || self.settings_searching()
            || self.connectivity_editing()
            || self.key_portfolio_editing()
            || self.assistant_intent_editing()
            || self.orbit_naming()
            || self.modal == Some(Modal::Unlock)
            || (self.presented_app().is_some() && self.app_input_focus.is_some())
    }
    pub fn secure_storage(&self) -> bool {
        self.secure_storage
    }
    pub fn set_secure_storage(&mut self, available: bool) {
        self.secure_storage = available;
        self.invalidate();
    }
    /// The supervisor owns the destination; effects never carry secret strings.
    pub fn take_secret(&mut self, out: &mut [u8; 128]) -> usize {
        if self.system.method != gen_system::credential::Method::Passphrase {
            let (secret, _) = self.take_system_secrets();
            let n = secret.as_bytes().len();
            out[..n].copy_from_slice(secret.as_bytes());
            return n;
        }
        let bytes = self.secret.as_str().as_bytes();
        let n = bytes.len();
        out[..n].copy_from_slice(bytes);
        self.secret.clear();
        n
    }
    pub fn native_navigation_style(&self, now: u64) -> Option<crate::navigation::Style> {
        let id = self.presented_app()?.id;
        self.native_routes
            .layers(id, self.app_scene.as_ref()?, now, self.handedness())
            .map(|(_, _, s)| s)
    }
    pub fn show_application(
        &mut self,
        id: AppId,
        scene: gen_app_contract::scene::AppScene,
        now: u64,
    ) {
        self.show_application_segments(id, scene, None, now);
    }
    pub(super) fn show_application_segments(
        &mut self,
        id: AppId,
        scene: gen_app_contract::scene::AppScene,
        segments: Option<alloc::sync::Arc<gen_app_contract::scene::segmented::SceneSet>>,
        now: u64,
    ) {
        if !self.task_owns_scene(id) {
            return;
        }
        let desktop_damage = self.desktop_windows.damage;
        self.reconcile_application_pointer(id, &scene, segments.as_deref(), now);
        use gen_app_contract::scene::{SceneDiff, segmented::Difference};
        let old_segments = self
            .app_segments
            .active
            .as_ref()
            .filter(|(owner, _)| *owner == id)
            .map(|(_, s)| s.clone());
        self.app_stats.received = self.app_stats.received.saturating_add(1);
        let difference = match (&segments, &old_segments) {
            (Some(next), Some(old)) => {
                let edit_mask = self.app_segments.edited_mask(old);
                match (
                    next.difference(old),
                    self.app_scene.as_ref().map(|old| scene.difference(old)),
                ) {
                    (Difference::Structure, _) | (_, Some(SceneDiff::Structure)) => {
                        Difference::Structure
                    }
                    (diff, head) => {
                        let mut nodes = edit_mask;
                        if let Difference::Content { nodes: changed } = diff {
                            nodes |= changed;
                        }
                        if let Some(SceneDiff::Content { nodes: changed }) = head {
                            nodes |= u128::from(changed);
                        }
                        if nodes == 0 {
                            Difference::Identical
                        } else {
                            Difference::Content { nodes }
                        }
                    }
                }
            }
            (None, None) => match self
                .app_scene
                .as_ref()
                .map_or(SceneDiff::Structure, |old| scene.difference(old))
            {
                SceneDiff::Identical => Difference::Identical,
                SceneDiff::Content { nodes } => Difference::Content {
                    nodes: u128::from(nodes),
                },
                SceneDiff::Structure => Difference::Structure,
            },
            _ => Difference::Structure,
        };
        self.app_segments.configure_inputs(segments.as_deref());
        // Captures survive content updates, but never target moved/replaced nodes.
        if difference == Difference::Structure {
            self.press = None;
            self.desktop_scene_changed(&scene, segments.as_deref());
        }
        self.app_text
            .update(id, &scene, self.app_scene.as_ref(), &mut self.app_stats);
        if self.modal == Some(Modal::Application(id))
            && self
                .app_scene
                .as_ref()
                .is_some_and(|previous| previous.chrome != scene.chrome)
        {
            // A new content origin invalidates captures from the previous view.
            self.press = None;
        }
        if self.app_input_focus.is_some_and(|id| {
            !application_segments::SceneView {
                head: &scene,
                set: segments.as_deref(),
            }
            .nodes()
            .any(|n| n.id == id && n.kind.input())
        }) {
            self.clear_application_input();
            self.keyboard.blur();
        }
        if let Some(set) = segments.as_deref() {
            self.vectors.scene_set(id, set, now, self.reduced_motion);
        } else {
            self.vectors.scene(id, &scene, now, self.reduced_motion);
        }
        let changed_native_route = self
            .app_scene
            .as_ref()
            .is_some_and(|old| old.navigation.route != scene.navigation.route);
        if self.modal == Some(Modal::Communication)
            && changed_native_route
            && let Some(old) = self.app_scene.as_ref()
        {
            self.native_routes.remember_scroll(
                id,
                old.navigation.route,
                self.communication.scroll.offset(),
            );
        }
        self.native_routes.accept_segments(
            self.catalog_item(id)
                .map(|r| r.route_owner)
                .unwrap_or(native_routes::Owner {
                    app: id,
                    artifact: [0; 32],
                    generation: 0,
                }),
            self.app_scene.as_ref(),
            &scene,
            old_segments,
            self.navigation_spec(),
            now,
            self.reduced_motion,
        );
        if self.modal == Some(Modal::Communication) && changed_native_route {
            let offset = self.native_routes.scroll(id, scene.navigation.route);
            let max = self.communication_scroll_max();
            self.communication.scroll.set_offset(offset, max);
        }
        if difference == Difference::Identical {
            self.app_segments.active = segments.map(|set| (id, set));
            self.app_stats.identical = self.app_stats.identical.saturating_add(1);
            return;
        }
        if let Some(previous) = self.app_scene.as_mut() {
            previous.clear();
        }
        self.app_scene = Some(scene);
        self.app_segments.active = segments.as_ref().map(|set| (id, set.clone()));
        match difference {
            Difference::Content { nodes } => {
                self.app_stats.local = self.app_stats.local.saturating_add(1);
                let layout = self.application_layout();
                let offset = self.application_offset(now);
                let view = application_segments::SceneView {
                    head: &scene,
                    set: segments.as_deref(),
                };
                for (i, node) in view.nodes().enumerate() {
                    if nodes & (1u128 << i) != 0 {
                        self.mark_application_region(layout.rect(node, offset));
                    }
                }
            }
            _ => {
                self.app_stats.full = self.app_stats.full.saturating_add(1);
                self.mark_dirty();
            }
        }
        self.revision = self.revision.wrapping_add(1);
        if self.desktop_canvas()
            && !self.animating(now)
            && let Some(window) = self.desktop_windows.owner.get(id)
        {
            self.desktop_windows.damage = desktop_damage;
            self.mark_desktop_region(desktop_windows::rect(window.bounds));
        }
    }
    /// Drop private UI payloads immediately on revocation. Administrative panels
    /// stay open; an application whose scene was discarded returns to Home.
    pub fn revoke_private_content(&mut self, now: u64) {
        self.revoke_private_content_inner(now, false);
    }
    fn revoke_private_content_inner(&mut self, now: u64, public_notifications: bool) {
        self.revoke_terminal();
        self.assistant_intent.clear(true);
        self.project_review.clear();
        self.clear_project_credential_owner();
        self.privacy.project_connections = None;
        if let PrivacyPage::Connections(id) = self.privacy.page {
            self.privacy.page = PrivacyPage::Application(id);
        }
        self.app_segments.clear();
        self.assistant_ui.clear(
            self.assistant.availability == gen_system::assistant::Availability::Busy
                && self.assistant.phase != gen_system::assistant::Phase::Review,
        );
        self.assistant = gen_system::assistant::Projection::UNAVAILABLE;
        self.widget_tags = None;
        self.keyboard.blur();
        self.clear_lock_handoff();
        self.communication.clear();
        self.action_center = action_center::Center::new();
        self.vectors.clear();
        self.native_routes.clear();
        self.route_motion = None;
        if matches!(self.modal, Some(Modal::AppMenu(_) | Modal::OrbitEditor)) {
            self.restore_parent(now);
        }
        self.app_menu = None;
        self.orbit_editor = None;
        self.workspace.clear();
        self.desktop_windows.clear();
        self.desktop_shell.clear();
        self.open_tasks = open_tasks::OpenTasks::new();
        if let Some(scene) = self.app_scene.as_mut() {
            scene.clear();
        }
        self.app_scene = None;
        self.app_text.clear();
        self.secret.clear();
        self.search.clear();
        self.settings_ui.clear();
        self.key_portfolio.clear();
        self.connections.clear();
        if public_notifications {
            self.notifications.redact();
        } else {
            self.notifications.clear();
        }
        self.system.zone_query.clear();
        self.clear_local_search();
        self.clear_application_input();
        if matches!(self.modal, Some(Modal::Application(_))) {
            self.navigate(Screen::Home, now);
        }
        self.system_changed();
    }
    pub fn clear_private_view(&mut self, now: u64) {
        self.clear_private_view_inner(now, false);
    }
    fn clear_private_view_inner(&mut self, now: u64, public_notifications: bool) {
        self.open_tasks = open_tasks::OpenTasks::new();
        self.back_gesture = None;
        self.revoke_private_content_inner(now, public_notifications);
        self.navigate(Screen::Home, now);
        self.invalidate();
    }
    pub fn animating(&self, now: u64) -> bool {
        self.animating_inner(now, true)
    }
    pub(crate) fn animating_inner(&self, now: u64, desktop_windows: bool) -> bool {
        self.animations(now, desktop_windows, true)
    }
    fn animations(&self, now: u64, desktop_windows: bool, apps_panel: bool) -> bool {
        if self.calls_animating(now) {
            return true;
        }
        if self.power_visible() {
            return !self.reduced_motion && now < self.power.started.saturating_add(240);
        }
        if self.screen_off() {
            return false;
        }
        if self.lock_animating(now) {
            return true;
        }
        if self.system.covered() {
            return self.keyboard.animating(now)
                || self.system.zones.scroll.animating(now)
                || (!self.reduced_motion
                    && (self.system.busy()
                        || self.system.feedback.active(now)
                        || (self.system.message != setup::Message::None
                            && now < self.system.message_at.saturating_add(120))
                        || self.system.motion.is_some_and(|m| m.active(now))));
        }
        self.system
            .handoff_at
            .is_some_and(|start| now < start.saturating_add(setup::STEP_MS))
            || (self.action_center.active()
                && (self.action_center.scroll.animating(now)
                    || (!self.reduced_motion
                        && now < self.action_center.started.saturating_add(160))))
            || self.key_portfolio.motion.is_some_and(|m| m.active(now))
            || (self.project_review.current.is_some()
                && (self.project_review.scroll.animating(now)
                    || (!self.reduced_motion
                        && !self.graphics_mode().minimal_motion()
                        && now < self.project_review.started.saturating_add(160))))
            || (self.project_credentials.request.is_some()
                && !self.reduced_motion
                && !self.graphics_mode().minimal_motion()
                && now < self.project_credentials.started.saturating_add(160))
            || self.notification_banner_animating(now)
            || self.connections.motion.is_some_and(|m| m.active(now))
            || self.communication.motion.is_some_and(|m| m.active(now))
            || self.widget_tags_animating(now)
            || self.communication.scroll.animating(now)
            || self.native_routes.animating(now)
            || self.search_scroll_animating(now)
            || self.open_tasks_animating(now)
            || self.controls_animating(now)
            || self.edit_animating()
            || self.library_edit_animating(now)
            || self.desktop_shell_animating(now, apps_panel)
            || (desktop_windows && self.desktop_transitions_animating(now))
            || (desktop_windows && self.desktop_window_animating(now))
            || self.workspace.animating(now)
            || self.route_animating(now, apps_panel)
            || (self.list_layout().is_some() && self.list_scroll.animating(now))
            || self.keyboard.animating(now)
            || (self.screen == Screen::Privacy
                && self.modal.is_none()
                && self.privacy.scroll().animating(now))
            || (self.screen == Screen::Applications
                && self.modal.is_none()
                && self.app_scroll.animating(now))
            || (self.widget_surface_uncovered()
                && (self.widget_scroll.animating(now)
                    || self.widget_scrollbar_fading(now)
                    || self.widget_reflow_animating(now)
                    || self.widget_edge_velocity() != 0))
    }
    fn transitioning(&self, now: u64) -> bool {
        self.route_animating(now, true)
    }
    fn route_animating(&self, now: u64, include_root_clock: bool) -> bool {
        if matches!(self.modal, Some(Modal::Controls | Modal::Communication)) {
            return self.shade.animating(now);
        }
        !self.reduced_motion
            && (self
                .route_motion
                .is_some_and(|m| m.active(now) && !m.tracking())
                || (include_root_clock && now < self.motion_until)
                || self.pager.animating(now)
                || self.launcher.animating(now, self.reduced_motion))
    }
    pub fn page_offset(&self, now: u64) -> i32 {
        self.pager.offset(now)
    }
    /// Only an already captured page gesture may continue into display margins.
    pub fn horizontal_dragging(&self) -> bool {
        self.modal.is_none()
            && self.screen.index().is_some()
            && self
                .press
                .is_some_and(|p| p.axis == Axis::Horizontal && p.y >= layout::HEADER_HEIGHT)
    }
    pub fn page_position(&self, now: u64) -> i32 {
        ((self.screen.index().unwrap_or(1) * crate::WIDTH as i32
            - self.handedness().direction(self.page_offset(now)))
            * 1024
            / crate::WIDTH as i32)
            .clamp(0, 2048)
    }
    /// The public field follows the launcher's existing clock. Covered sources
    /// retain their pose; native windows use their actual launcher parent.
    pub fn wallpaper_offset(&self, now: u64) -> gen_graphics::wallpaper::Offset {
        if layout::desktop::ENABLED {
            return gen_graphics::wallpaper::Offset::default();
        }
        let position = if self.session_covered() {
            1024
        } else if self.screen.index().is_none()
            || self.window_compositing()
            || matches!(self.modal, Some(Modal::Application(_)))
            || matches!(self.covered_modal(), Some(Modal::Application(_)))
        {
            self.window_background().index().unwrap_or(1) * 1024
        } else if self.modal == Some(Modal::Controls) {
            let source = self.controls_source_layout();
            match source.space {
                crate::launcher_space::LauncherSpace::Widgets => 1024 - source.progress,
                crate::launcher_space::LauncherSpace::Home => 1024,
                crate::launcher_space::LauncherSpace::Applications => 1024 + source.progress,
            }
        } else {
            self.page_position(now)
        };
        let mut offset = gen_graphics::wallpaper::Offset::page(
            position,
            self.reduced_motion || self.graphics_mode().minimal_motion(),
        );
        offset.x = self.handedness().direction(offset.x);
        offset
    }
    pub(crate) fn source_visual(&self) -> gen_desktop::appearance::Visual {
        let mut visual = self.desktop.appearance();
        if self.modal == Some(Modal::Preferences)
            && let Some(press) = self
                .press
                .filter(|p| matches!(p.action, Some(Action::RefractionSlider(_))))
        {
            visual.glass = visual.glass.with_refraction(press.slider_origin);
        }
        visual
    }
    pub fn launcher_layout(&self, now: u64) -> crate::launcher_space::LauncherLayout {
        if layout::desktop::ENABLED && self.screen.index().is_some() {
            return layout::desktop::launcher(self, now);
        }
        if self.modal == Some(Modal::Controls) {
            return self
                .controls_source_layout()
                .translated(self.controls_extent(now));
        }
        let l = crate::launcher_space::LauncherLayout::new(self.page_position(now), 0)
            .with_handedness(self.handedness())
            .with_communication(if self.modal == Some(Modal::Communication) {
                self.progress(now) as i32
            } else {
                0
            });
        if self.home_search_visible() {
            l.with_search_insertion(if self.search_visible() {
                self.search_progress(now)
            } else {
                1024
            })
        } else {
            l
        }
    }
    pub fn app_scroll_offset(&self) -> i32 {
        self.app_scroll.offset()
    }
    fn notice_expired(&self, now: u64) -> bool {
        self.toast_until > self.last_frame && now >= self.toast_until
    }
    pub fn progress(&self, now: u64) -> u32 {
        if matches!(self.modal, Some(Modal::Controls | Modal::Communication)) {
            return (self.shade.extent(now) * 1024 / shade::EXTENT) as u32;
        }
        if self.reduced_motion || now >= self.motion_until {
            return 1024;
        }
        let duration = self.overlay_duration();
        let t = (now.saturating_sub(self.motion_start).min(duration) * 1024 / duration) as u32;
        let i = 1024 - t;
        let p = 1024 - u64::from(i).pow(3) / (1024 * 1024);
        if self.closing {
            1024 - p as u32
        } else {
            p as u32
        }
    }
    pub fn radial_progress(&self, now: u64) -> i32 {
        self.launcher.radial(now, self.reduced_motion)
    }
    pub fn search_progress(&self, now: u64) -> i32 {
        self.launcher.morph(now, self.reduced_motion)
    }

    fn changed(&mut self, now: u64, animate: bool) {
        self.invalidate();
        self.pager = pager::Pager::new();
        if animate && !self.reduced_motion {
            self.motion_start = now;
            self.motion_until = now.saturating_add(TRANSITION_MS);
        }
    }
    fn overlay_duration(&self) -> u64 {
        if matches!(self.modal, Some(Modal::AppMenu(_) | Modal::OrbitEditor)) {
            app_menu::DURATION
        } else {
            TRANSITION_MS
        }
    }
    pub fn navigate(&mut self, screen: Screen, now: u64) {
        self.navigate_with_transition(screen, self.navigation_spec(), now);
    }
    pub fn navigate_with_transition(
        &mut self,
        screen: Screen,
        spec: crate::navigation::Spec,
        now: u64,
    ) {
        if self.desktop_navigate(screen, now) {
            return;
        }
        if self.editing() {
            self.end_edit();
        }
        if matches!(self.modal, Some(Modal::AppMenu(_))) {
            self.restore_parent(now);
        }
        self.app_menu = None;
        self.orbit_editor = None;
        let source = self.route();
        if screen.index().is_none() && self.workspace.task(AppId::Settings).is_none() {
            let origin = self.launch_origin(AppId::Settings, now);
            let launcher = self.launcher_return();
            self.workspace.open(AppId::Settings, origin);
            if let Some(task) = self.workspace.tasks[0].as_mut() {
                task.launcher = Some(launcher);
            }
        }
        self.workspace.motion = None;
        self.workspace.gesture = None;
        if self.screen == screen && self.modal.is_none() && !self.search_visible() {
            if screen == Screen::Privacy {
                self.enter_privacy();
                self.start_route_transition(source, crate::navigation::Direction::Back, spec, now);
            }
            return;
        }
        if screen.index().is_some() {
            self.navigation.clear();
        } else {
            if matches!(self.modal, Some(Modal::Controls | Modal::Communication)) {
                self.restore_parent(now);
            }
            self.remember();
        }
        if screen == Screen::Privacy {
            self.enter_privacy();
        }
        self.store_pending = None;
        self.store_busy = false;
        self.search.cancel();
        self.clear_application_input();
        self.secret.clear();
        self.keyboard.blur();
        let old = self.screen;

        self.screen = screen;
        self.modal = None;
        self.list_scroll.set_offset(0, 0);
        self.prepare_settings_page(screen, now);
        self.shade = shade::Shade::new();
        self.closing = false;
        if screen.index().is_some() {
            self.launcher.reset();
        }
        if old.index().is_some() && screen.index().is_some() && old != screen {
            self.set_search_context_for_current_space();
        }
        self.changed(now, true);
        self.start_route_transition(source, crate::navigation::Direction::Forward, spec, now);
        if let (Some(from), Some(to)) = (old.index(), screen.index())
            && from != to
        {
            self.pager.settle(
                self.handedness().direction((to - from).signum()) * crate::WIDTH as i32,
                now,
                self.reduced_motion,
            );
        }
    }
    pub fn open(&mut self, modal: Modal, now: u64) {
        if modal == Modal::Notifications {
            self.notifications.refresh = true;
        }
        if modal == Modal::Controls && self.modal != Some(Modal::Controls) {
            self.controls_source = Some(self.launcher_layout(now));
            self.controls.begin(self.header_layout());
        }
        self.route_motion = None;
        if let Modal::AppMenu(id) = modal {
            self.open_app_menu(id, now, false);
            return;
        }
        if matches!(self.modal, Some(Modal::AppMenu(_))) {
            self.restore_parent(now);
        }
        if self.modal == Some(modal) && !self.closing {
            return;
        }
        if self.modal == Some(Modal::Unlock) {
            return;
        }
        self.app_menu = None;
        self.orbit_editor = None;
        if modal == Modal::Unlock {
            self.device.screen = DeviceScreen::Challenge;
            self.workspace.clear();
            self.navigation.clear();
        } else if self.modal != Some(modal) {
            if matches!(
                (self.modal, modal),
                (Some(Modal::Application(_)), Modal::Application(_))
            ) {
                self.restore_parent(now);
            }
            self.remember();
        }
        self.clear_application_input();
        self.secret.clear();
        if modal != Modal::Controls {
            self.search.cancel();
        }
        self.keyboard.blur();
        if self.modal != Some(modal) {
            self.shade = shade::Shade::new();
        }
        self.modal = Some(modal);
        if modal != Modal::Controls {
            self.list_scroll.set_offset(0, 0);
        }
        if !self.store_visible() {
            self.store_pending = None;
            self.store_busy = false;
        }
        self.closing = false;
        if modal != Modal::Controls {
            self.launcher.reset();
        }
        self.changed(now, modal != Modal::Controls);
        if modal == Modal::Unlock {
            self.keyboard.focus_context(
                crate::keyboard::Context {
                    kind: crate::keyboard::InputKind::Text,
                    sensitive: true,
                },
                now,
                0,
                self.reduced_motion,
            );
        }
        if matches!(modal, Modal::Controls | Modal::Communication) {
            self.motion_until = now;
            self.shade.settle(true, now, self.reduced_motion);
        }
    }
    pub fn close(&mut self, now: u64) {
        if layout::desktop::ENABLED
            && self.screen == Screen::Applications
            && self.modal.is_none()
            && !self.search_visible()
        {
            self.navigate(Screen::Home, now);
            return;
        }
        if layout::desktop::ENABLED && self.modal == Some(Modal::Application(AppId::Settings)) {
            if self.keyboard.visible() {
                self.keyboard.hide(now, self.reduced_motion);
                self.mark_dirty();
            } else {
                self.desktop_settings_back(now);
            }
            return;
        }
        if self.close_notification_preferences(now) {
            return;
        }
        if self.close_key_portfolio(now) {
            return;
        }
        if self.public_calls_expanded() {
            self.expand_calls(false, now);
            return;
        }
        if self.screen.is_settings() && self.modal.is_none() && self.close_connection() {
            return;
        }
        if self.widget_tags_editing() {
            self.finish_widget_tags(now);
            return;
        }
        if self.settings_searching() && self.keyboard.visible() {
            self.keyboard.hide(now, self.reduced_motion);
            self.mark_dirty();
            return;
        }
        if self.modal.is_none() && self.settings_search_results() {
            self.settings_ui.clear_query();
            self.settings_ui.stop_search();
            self.keyboard.blur();
            self.list_scroll.set_offset(0, self.list_max());
            self.mark_dirty();
            return;
        }
        if self.modal.is_none() && self.editing() {
            self.end_edit();
            return;
        }
        if self.modal == Some(Modal::Communication) {
            if self.keyboard.visible() {
                self.clear_application_input();
                self.keyboard.hide(now, self.reduced_motion);
                self.mark_dirty();
                return;
            }
            if self.search_visible() {
                self.close_search(now);
                return;
            }
            if self.presented_app().is_none()
                || self
                    .app_scene
                    .as_ref()
                    .is_none_or(|s| !s.chrome.can_go_back)
            {
                use gen_app_contract::communication::Route;
                match self.communication.route {
                    Route::Conversation { .. } => {
                        self.change_communication_route(Route::Messages, now);
                        self.communication.refresh = true;
                        return;
                    }
                    Route::HistoryEntry { filter, .. } => {
                        self.change_communication_route(filter.route(), now);
                        self.communication.refresh = true;
                        return;
                    }
                    Route::Contact(_) | Route::ManageContacts => {
                        self.change_communication_route(Route::Contacts, now);
                        self.communication.refresh = true;
                    }
                    Route::ComposeMessage => {
                        self.change_communication_route(Route::Messages, now);
                        self.communication.refresh = true;
                    }
                    Route::Calls(
                        gen_app_contract::communication::CallsPage::History(_)
                        | gen_app_contract::communication::CallsPage::Voicemail,
                    ) => {
                        self.change_communication_route(
                            Route::root(gen_app_contract::communication::Tab::Calls),
                            now,
                        );
                        self.communication
                            .defer_owner_resume(gen_app_contract::communication::Tab::Calls);
                    }
                    _ => self.dismiss_communication(now),
                }
                return;
            }
        }
        if self.presented_app().is_some()
            && self
                .app_scene
                .as_ref()
                .is_some_and(|s| s.chrome.can_go_back)
        {
            self.clear_application_input();
            self.keyboard.hide(now, self.reduced_motion);
            self.press = None;
            self.pending_app_event = Some(gen_app_contract::scene::AppEvent::Back);
            self.mark_dirty();
            return;
        }
        if matches!(self.modal, Some(Modal::Application(_)))
            || (self.modal.is_none() && self.screen == Screen::Settings)
        {
            self.window_home(now, true);
            return;
        }
        if self.search_visible() {
            self.close_search(now);
            return;
        }
        if self.modal.is_none() && self.radial_back(now) {
            return;
        }
        if self.modal == Some(Modal::Unlock) {
            return;
        }
        if self.store_visible() && self.modal != Some(Modal::Controls) {
            self.store_pending = None;
            self.store_busy = false;
        }
        self.clear_application_input();
        self.secret.clear();
        if self.modal.is_none() && self.screen == Screen::Privacy {
            self.privacy_back(now);
            return;
        }
        if matches!(self.modal, Some(Modal::Controls | Modal::Communication)) {
            if self.modal == Some(Modal::Communication) {
                self.dismiss_communication(now);
                return;
            }
            self.redraw_overlay();
            self.shade.settle(false, now, self.reduced_motion);
            self.closing = true;
            self.finish_controls(now);
            return;
        }
        if self.modal.is_some() && !self.closing {
            self.cancel_menu_touch();
            self.keyboard.hide(now, self.reduced_motion);
            self.press = None;
            self.drag = None;
            self.mark_dirty();
            if self.reduced_motion {
                self.restore_parent(now);
            } else {
                self.closing = true;
                self.motion_start = now;
                self.motion_until = now.saturating_add(self.overlay_duration());
            }
        } else if self.modal.is_none() {
            self.launcher.reset();
            self.invalidate();
            if self.screen.index().is_none() {
                self.restore_parent(now);
            }
        }
    }
    pub(crate) fn advance(&mut self, now: u64) {
        self.expire_notification_banner(now);
        self.advance_calls(now);
        self.advance_widget_tags(now);
        self.advance_device_presentation(now);
        if self.system.covered() {
            self.advance_setup(now);
            return;
        }
        if self.action_center.active() {
            let max = self.action_center.max();
            self.action_center.scroll.advance(now, max);
            let changed = self.action_center.scroll.final_frame(now, self.last_frame)
                || self.last_frame < self.action_center.started.saturating_add(160)
                    && now >= self.action_center.started.saturating_add(160);
            if changed {
                self.mark_dirty();
            }
        }
        let native_animating = self.native_routes.animating(self.last_frame);
        self.native_routes.advance(now);
        if native_animating {
            self.mark_dirty();
        }
        if self.route_motion.is_some_and(|m| !m.active(now)) {
            self.route_motion = None;
        }
        self.advance_desktop_shell(now);
        self.advance_desktop_transitions(now);
        self.advance_workspace(now);
        self.advance_communication(now);
        self.advance_connectivity(now);
        self.advance_key_portfolio(now);
        self.advance_project_review(now);
        self.advance_project_credentials(now);
        self.advance_open_tasks(now);
        self.advance_controls(now);
        self.finish_controls(now);
        self.advance_launcher(now);
        if !matches!(self.modal, Some(Modal::Controls | Modal::Communication))
            && self.closing
            && now >= self.motion_until
        {
            self.restore_parent(now);
        }
        if self.list_layout().is_some() {
            self.list_scroll.advance(now, self.list_max_at(now));
            self.reveal_connectivity_focus(now);
        }
        self.app_scroll.advance(
            now,
            if self.search_replaces_content() {
                self.search_scroll_max()
            } else {
                self.library_scroll_max(now)
            },
        );
        let privacy_max = self.privacy_scroll_max();
        self.privacy.scroll_mut().advance(now, privacy_max);
        self.advance_widgets(now);
        self.advance_library_edit(now);
        if self.query_active()
            && !self.closing
            && let Some(edit) = self.keyboard.tick(now)
            && let Some(Effect::AppEvent(_, event)) = self.edit_text(edit, now)
        {
            if let Some(gen_app_contract::scene::AppEvent::TextChanged(_, text)) =
                self.pending_app_event.as_mut()
            {
                text.clear();
            }
            self.pending_app_event = Some(event);
        }
        self.begin_hold(now);
    }
    fn advance_launcher(&mut self, now: u64) {
        let was_closing = self.launcher.closing();
        self.launcher.advance(now, self.reduced_motion);
        if was_closing && !self.launcher.searching() {
            self.finish_search_restore();
            self.keyboard.blur();
            self.mark_dirty();
        }
    }
    /// Refresh trusted state without stealing an in-progress touch gesture.
    pub fn system_changed(&mut self) {
        self.mark_dirty();
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn invalidate(&mut self) {
        self.cancel_application_pointer(self.last_frame);
        self.cancel_open_task_gesture(self.last_frame);
        self.cancel_library_edit();
        self.cancel_widget_edit();
        self.cancel_controls_touch();
        self.cancel_menu_touch();
        self.keyboard.cancel();
        if self.shade.tracking() {
            self.shade.reset_pull();
            if !self.shade.opened()
                && matches!(self.modal, Some(Modal::Controls | Modal::Communication))
            {
                self.restore_parent(self.last_frame);
                return;
            }
        }
        self.mark_dirty();
        self.press = None;
        self.drag = None;
        self.app_scroll.stop(if self.search_replaces_content() {
            self.search_scroll_max()
        } else {
            self.library_scroll_max(self.last_frame)
        });
        self.widget_scroll.stop(self.widget_scroll_max());
        let privacy_max = self.privacy_scroll_max();
        self.privacy.scroll_mut().stop(privacy_max);
        if self.list_layout().is_some() {
            self.list_scroll.stop(self.list_max());
        }
        self.widget_scrollbar_until = 0;
        self.pager = pager::Pager::new();
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn notify(&mut self, message: &'static str, now: u64) {
        self.toast = self.tr(message);
        self.toast_until = now.saturating_add(2800);
        // Chrome-only content: keep the retained page/backdrop revisions.
        // Expiry already owns its redraw deadline in needs_frame.
        self.mark_dirty();
    }
    fn redraw_overlay(&mut self) {
        if self.modal == Some(Modal::Controls) {
            self.cancel_controls_touch();
        }
        self.mark_dirty();
        self.press = None;
        self.drag = None;
        self.pager = pager::Pager::new();
    }
    pub fn needs_frame(&self, now: u64) -> bool {
        self.needs_frame_at_interval(now, crate::theme::FRAME_MS)
    }
    /// Explicit idle wakeups share one scheduler slot, without making a
    /// deferred public task icon an animation that redraws every frame.
    pub fn presentation_deadline(&self) -> Option<u64> {
        self.vector_deadline()
            .into_iter()
            .chain(self.open_tasks_deadline())
            .chain(self.notification_banner_deadline())
            .chain(self.desktop_tooltip_deadline())
            .min()
    }
    pub fn needs_frame_at_interval(&self, now: u64, interval_ms: u64) -> bool {
        self.frame_due(now, interval_ms, true)
    }
    fn frame_due(&self, now: u64, interval_ms: u64, apps_panel: bool) -> bool {
        if self.public_calls_visible()
            && self.calls_final_frame()
            && now.saturating_sub(self.last_frame) >= interval_ms.max(1)
        {
            return true;
        }
        if self.power_visible() {
            return self.dirty
                || (self.last_frame < self.power.started.saturating_add(240)
                    && now.saturating_sub(self.last_frame) >= interval_ms.max(1));
        }
        if self.screen_off() {
            return self.dirty;
        }
        if self.lock_needs_frame(now, self.last_frame, interval_ms) {
            return true;
        }
        if self.system.covered() {
            return self.setup_needs_frame(now, self.last_frame, interval_ms);
        }
        if self.device.screen == DeviceScreen::Locked {
            return self.dirty || now / 1000 != self.last_second;
        }
        self.dirty
            || self.desktop_tooltip_deadline().is_some_and(|at| now >= at)
            || self.notification_banner_needs_frame(now, self.last_frame, interval_ms)
            || self.widget_tags_final_frame(now)
            || self.vectors.changed
            || (self.navigation_hint_changed(now)
                && now.saturating_sub(self.last_frame) >= interval_ms.max(1))
            || self
                .workspace
                .motion
                .is_some_and(|m| now >= m.start + workspace::WINDOW_MS)
            || self.route_motion.is_some_and(|m| !m.active(now))
            || (self.native_routes.animating(self.last_frame) && !self.native_routes.animating(now))
            || self
                .communication
                .motion
                .is_some_and(|m| m.active(self.last_frame) && !m.active(now))
            || (self.desktop_window_animating(self.last_frame)
                && !self.desktop_window_animating(now))
            || self.desktop_transitions_final_frame(now, self.last_frame)
            || self.desktop_shell_final_frame(now, self.last_frame)
            || self.open_tasks_needs_frame(now, self.last_frame)
            || self.controls_final_frame(now, self.last_frame)
            || self.library_edit_final_frame(now)
            || self.keyboard.needs_frame(now, self.last_frame)
            || self.system.handoff_at.is_some_and(|s| {
                self.last_frame < s.saturating_add(setup::STEP_MS)
                    && now >= s.saturating_add(setup::STEP_MS)
            })
            || (matches!(self.modal, Some(Modal::Controls | Modal::Communication))
                && self.shade.final_frame(now, self.last_frame))
            || now / 1000 != self.last_second
            || (self.animations(now, true, apps_panel)
                && now.saturating_sub(self.last_frame) >= interval_ms.max(1))
            || (self.motion_until > self.last_frame && now >= self.motion_until)
            || self.launcher.final_frame(now, self.last_frame)
            || self.pager.final_frame(now, self.last_frame)
            || self.app_scroll.final_frame(now, self.last_frame)
            || (self.list_layout().is_some() && self.list_scroll.final_frame(now, self.last_frame))
            || (self.screen == Screen::Privacy
                && self.modal.is_none()
                && self.privacy.scroll().final_frame(now, self.last_frame))
            || (self.widget_surface_uncovered()
                && (self.widget_scroll.final_frame(now, self.last_frame)
                    || self.widget_reflow_final_frame(now, self.last_frame)
                    || (self.last_frame < self.widget_scrollbar_until
                        && now >= self.widget_scrollbar_until)))
            || self.notice_expired(now)
            || self.widget_hold_pending(now)
            || self.library_hold_pending(now)
            || self.press.is_some_and(|p| {
                !p.moved
                    && !p.held
                    && self.drag.is_none()
                    && now.saturating_sub(p.started) >= 450
                    && matches!(
                        p.action,
                        Some(
                            Action::Control(_)
                                | Action::EditWidget(_)
                                | Action::Launch(_)
                                | Action::ResumeTask(_)
                                | Action::SearchSelection(_)
                        )
                    )
            })
    }
    pub(crate) fn presented(&mut self, now: u64) {
        self.project_review_presented(now);
        self.project_credentials_presented(now);
        self.desktop_windows.damage = crate::DamageSet::empty();
        self.app_damage = None;
        self.vectors.changed = false;
        self.dirty = false;
        self.last_second = now / 1000;
        self.last_frame = now;
    }
    pub(crate) fn pressed(&self, action: Action) -> bool {
        self.press
            .is_some_and(|p| p.action == Some(action) && !p.moved)
    }
    pub fn command(&mut self, line: &str, now: u64) -> bool {
        if (self.session_covered() || self.lock_handoff_active(now))
            && line.trim().starts_with("ui ")
        {
            return true;
        }
        match line.trim() {
            "ui windowed" => self.set_window_mode(gen_desktop::windows::Mode::Windowed, now),
            "ui immersive" => self.set_window_mode(gen_desktop::windows::Mode::Immersive, now),
            "ui home" => self.navigate(Screen::Home, now),
            "ui widgets" => self.navigate(Screen::Widgets, now),
            "ui apps" => self.navigate(Screen::Applications, now),
            "ui privacy" => self.navigate(Screen::Privacy, now),
            "ui activity" => self.navigate(Screen::Activity, now),
            "ui settings" => self.navigate(Screen::Settings, now),
            "ui details" => self.navigate(Screen::Privacy, now),
            "ui controls" => self.open(Modal::Controls, now),
            "ui search" => self.open_search(now),
            "ui account" => self.open(Modal::Account, now),
            "ui data" => self.open(Modal::DataSharing, now),
            "ui add-widget" => self.open(Modal::WidgetEditor(None), now),
            "ui radial" => {
                let _ = self.activate(Action::Radial, now);
            }
            "ui close" => self.close(now),
            "ui motion" => {
                self.activate(Action::ReducedMotion, now);
            }
            "ui contrast" => {
                self.activate(Action::Contrast, now);
            }
            _ => return false,
        }
        true
    }
}

mod actions;
mod assistant;
pub(crate) mod desktop_shell;
mod device;
mod power;
pub(crate) mod setup;
pub use device::{AuthenticationFeedback, AuthenticationStatus, DeviceScreen};
pub use power::PowerStage;
mod app_menu;
mod library;
pub(crate) mod orbit;
pub use app_menu::AppMenuAction;
pub use orbit::OrbitAction;
pub(crate) mod action_center;
mod application;
mod application_segments;
pub(crate) mod assistant_intent;
mod back_gesture;
pub(crate) mod desktop_windows;
mod gestures;
mod graphics;
mod header;
mod keyboard;
mod launcher;
mod lists;
mod native_routes;
mod navigation;
mod pager;
mod privacy;
pub(crate) mod project_connections;
pub(crate) mod project_credentials;
mod project_review;
mod route;
mod store;
pub use privacy::PrivacyPage;
mod communication;
pub(crate) mod connectivity;
pub(crate) mod connectivity_rows;
mod controls;
pub(crate) mod esim;
mod motion;
pub mod scroll;
mod settings;
mod shade;
mod widget_tags;
mod widgets;

impl UiState {
    pub(crate) fn vector_composition_changed(&mut self) {
        self.composition_revision = self.composition_revision.saturating_add(1);
    }
    pub(crate) fn vector_only(&self, now: u64) -> bool {
        self.vectors.changed
            && !self.dirty
            && !self.animating(now)
            && !self.interacting()
            && now / 1000 == self.last_second
            && !self.notice_expired(now)
            && !self.navigation_hint_changed(now)
            && matches!(self.modal, Some(Modal::Application(_)))
    }
    pub(crate) fn mark_dirty(&mut self) {
        self.desktop_windows.damage = crate::DamageSet::full();
        self.refresh_local_search();
        self.app_damage = None;
        self.dirty = true;
        self.composition_revision = self.composition_revision.saturating_add(1);
    }
    /// Saturation forbids reuse rather than making an old preparation current.
    pub fn composition_revision(&self) -> Option<u64> {
        (self.composition_revision != u64::MAX).then_some(self.composition_revision)
    }
    pub fn controls_source_layout(&self) -> crate::launcher_space::LauncherLayout {
        self.controls_source
            .unwrap_or_else(|| crate::launcher_space::LauncherLayout::new(1024, 0))
    }
    pub fn controls_extent(&self, now: u64) -> i32 {
        if self.modal == Some(Modal::Controls) {
            self.shade.extent(now)
        } else {
            0
        }
    }
    pub fn controls_expanded(&self, now: u64) -> bool {
        self.modal == Some(Modal::Controls)
            && !self.closing
            && !self.shade.tracking()
            && !self.shade.animating(now)
            && self.shade.extent(now) == shade::EXTENT
    }
    fn finish_controls(&mut self, now: u64) {
        if matches!(self.modal, Some(Modal::Controls | Modal::Communication))
            && self.closing
            && !self.shade.tracking()
            && !self.shade.animating(now)
        {
            if self.modal == Some(Modal::Communication) {
                self.finish_communication(now);
            } else {
                self.restore_parent(now);
            }
        }
    }
    fn release_controls(&mut self, now: u64, cancel: bool) {
        self.shade
            .release(self.motion_time(now), now, self.reduced_motion, cancel);
        self.closing = !self.shade.opened();
        if self.closing && self.modal == Some(Modal::Communication) {
            self.communication.cancel_request();
        }
        self.redraw_overlay();
        self.finish_controls(now);
    }
}

pub(crate) mod open_tasks;
mod search;
pub use application::PresentedApp;
pub use workspace::AppMount;

mod system_gestures;
pub(crate) mod terminal;
pub(crate) mod workspace;

mod navigation_hint;

pub(crate) mod key_portfolio;
pub(crate) mod notifications;

mod calls;
