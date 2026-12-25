//! Settings owns one local query and bounded public result indices. Scrolling
//! and route animations remain owned by the common list/navigation machinery.
use super::*;
use crate::settings::{
    self as model, Kind, SettingsPage as P, Slider, SystemPreference as Preference, Toggle,
};
use gen_system::setup::{BootPhase, Settings};

pub(crate) struct SettingsUi {
    color_target: gen_desktop::appearance::ColorTarget,
    query: gen_desktop::text::TextBuffer<64>,
    focused: bool,
    results: [u16; model::RESULT_CAPACITY],
    count: usize,
    catalog: Option<u64>,
    pub pending: Option<Settings>,
    pub failed: bool,
}
impl SettingsUi {
    pub const fn new() -> Self {
        Self {
            color_target: gen_desktop::appearance::ColorTarget::Glass,
            query: gen_desktop::text::TextBuffer::new(),
            focused: false,
            results: [u16::MAX; model::RESULT_CAPACITY],
            count: 0,
            catalog: None,
            pending: None,
            failed: false,
        }
    }
    pub fn clear(&mut self) {
        // Revocation discards private queries and pending payloads while the
        // public administrative route stays open. Its colour owner stays too.
        let color_target = self.color_target;
        self.query.clear();
        *self = Self {
            color_target,
            ..Self::new()
        };
    }
    pub fn clear_query(&mut self) {
        self.query.clear();
        self.catalog = None;
        self.count = 0;
    }
    pub fn stop_search(&mut self) {
        self.focused = false;
    }
}
impl Screen {
    pub fn settings_page(self) -> Option<P> {
        match self {
            Self::Setting(p) => Some(p),
            Self::DeviceSettings => Some(P::Security),
            _ => None,
        }
    }
    pub fn is_settings(self) -> bool {
        self == Self::Settings || self.settings_page().is_some()
    }
}
impl UiState {
    pub(crate) fn appearance_color_target(&self) -> gen_desktop::appearance::ColorTarget {
        self.settings_ui.color_target
    }
    pub(super) fn open_appearance_color(
        &mut self,
        target: gen_desktop::appearance::ColorTarget,
        now: u64,
    ) {
        if self.settings_ui.color_target != target {
            // A live RGB capture belongs to its original owner. Selecting a
            // new owner on the same route cancels it and retires cached views.
            self.press = None;
            self.settings_ui.color_target = target;
            self.system_changed();
        }
        self.navigate(Screen::Setting(P::Color), now);
    }
    pub(super) fn press_slider_origin(&self, action: Option<Action>) -> u8 {
        match action {
            Some(Action::SettingsSlider(kind, _)) => self.settings_slider_value(kind),
            Some(Action::RefractionSlider(_)) => self.desktop.glass_refraction(),
            _ => 0,
        }
    }
    pub(crate) fn settings_slider_value(&self, kind: Slider) -> u8 {
        let visual = self.desktop.appearance();
        match kind {
            Slider::Brightness => self.desktop.brightness(),
            Slider::Refraction => visual.glass.refraction(),
            Slider::Transparency => visual.glass.transparency(),
            Slider::GlassBorder => visual.glass.border(),
            Slider::Concentration => visual.glass.concentration(),
            Slider::Red => visual.color(self.settings_ui.color_target).channel(0),
            Slider::Green => visual.color(self.settings_ui.color_target).channel(1),
            Slider::Blue => visual.color(self.settings_ui.color_target).channel(2),
        }
    }
    pub fn settings_query(&self) -> &str {
        self.settings_query_for(self.settings_screen())
    }
    pub(crate) fn settings_query_for(&self, screen: Screen) -> &str {
        if screen.settings_page() == Some(P::TimeZone) {
            self.system.zone_query.as_str()
        } else {
            self.settings_ui.query.as_str()
        }
    }
    pub(crate) fn settings_query_cursor_for(&self, screen: Screen) -> usize {
        if screen.settings_page() == Some(P::TimeZone) {
            self.system.zone_query.cursor()
        } else {
            self.settings_ui.query.cursor()
        }
    }
    pub(crate) fn settings_searching(&self) -> bool {
        !self.settings_blocked()
            && self.settings_screen().is_settings()
            && self.settings_ui.focused
            && matches!(
                self.settings_screen(),
                Screen::Settings | Screen::Setting(P::TimeZone)
            )
    }
    pub(crate) fn settings_field_count(&self) -> usize {
        self.field_count
    }
    pub fn settings_result_count(&self) -> usize {
        self.settings_ui.count
    }
    pub(crate) fn settings_search_results(&self) -> bool {
        self.settings_screen() == Screen::Settings && self.settings_has_query()
    }
    pub(crate) fn settings_has_query(&self) -> bool {
        !self.settings_ui.query.as_str().trim().is_empty()
    }
    pub(crate) fn settings_result(&self, index: usize) -> Option<u16> {
        (index < self.settings_ui.count).then(|| self.settings_ui.results[index])
    }
    pub(super) fn refresh_settings_search(&mut self) {
        if self.settings_ui.catalog == Some(self.catalog_revision) {
            return;
        }
        self.settings_ui.catalog = Some(self.catalog_revision);
        self.settings_ui.count = 0;
        let query = self.settings_ui.query.as_str().trim();
        if query.is_empty() {
            return;
        }
        // Strong title matches precede aliases/categories. Search never invokes
        // the matched setting: it opens its owning page for explicit review.
        for strong in [true, false] {
            for (i, entry) in model::ENTRIES.iter().enumerate() {
                if !entry.searchable() {
                    continue;
                }
                let title = model::matches(query, entry.title.0, entry.title.1, "");
                if title == strong
                    && model::matches(query, entry.title.0, entry.title.1, entry.tags)
                {
                    self.settings_ui.results[self.settings_ui.count] = i as u16;
                    self.settings_ui.count += 1;
                }
            }
            if strong {
                for i in 0..self.app_count() {
                    if let Some(id) = self.installed_app(i)
                        && model::matches(query, self.app_label(id), "", "")
                    {
                        self.settings_ui.results[self.settings_ui.count] = 0x8000 | i as u16;
                        self.settings_ui.count += 1;
                    }
                }
            }
        }
    }
    pub(super) fn prepare_settings_page(&mut self, screen: Screen, now: u64) {
        self.prepare_key_portfolio_page(screen);
        self.connections.leave();
        self.connections.refresh = Self::connectivity_page(screen);
        self.settings_ui.focused = false;
        if screen.index().is_some() {
            self.settings_ui.clear_query();
            self.system.zone_query.clear();
        }
        if screen.settings_page() == Some(P::TimeZone) {
            self.system.zone_query.clear();
            self.refresh_settings_zones(now);
            let selected = (0..self.system.zones.len())
                .position(|i| self.system.zones.get(i) == Some(self.system.settings.timezone))
                .unwrap_or(0);
            self.list_scroll.set_offset(
                selected as i32 * layout::settings::ROW_HEIGHT,
                self.list_max(),
            );
        }
    }
    fn refresh_settings_zones(&mut self, now: u64) {
        let viewport = self.settings_viewport(now);
        self.system.zones.refresh(
            self.system.zone_query.as_str(),
            self.system.settings.timezone,
            viewport,
        );
    }
    pub(crate) fn focus_settings(&mut self, now: u64) {
        if !self.settings_screen().is_settings() || self.settings_blocked() {
            return;
        }
        self.settings_ui.focused = true;
        self.keyboard.focus(now, 0, self.reduced_motion);
        self.refresh_settings_search();
        self.mark_dirty();
    }
    pub(crate) fn edit_settings(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if edit == Edit::Submit {
            if self.settings_screen() == Screen::Settings && self.settings_ui.count > 0 {
                return self.activate_settings_result(0, now);
            }
            self.keyboard.hide(now, self.reduced_motion);
            self.mark_dirty();
            return None;
        }
        let query = if self.settings_screen().settings_page() == Some(P::TimeZone) {
            &mut self.system.zone_query
        } else {
            &mut self.settings_ui.query
        };
        match edit {
            Edit::Insert(c) => {
                query.insert(c);
            }
            Edit::Backspace => query.delete_backward(),
            Edit::Move(n) => query.move_cursor(n),
            Edit::Clear => query.clear(),
            Edit::Submit => {}
        }
        self.settings_ui.catalog = None;
        if self.settings_screen().settings_page() == Some(P::TimeZone) {
            self.refresh_settings_zones(now);
        } else {
            self.refresh_settings_search();
        }
        self.list_scroll.set_offset(0, self.list_max());
        self.keyboard.reset_caret(now);
        self.press = None;
        self.mark_dirty();
        None
    }
    pub(crate) fn activate_settings_result(&mut self, index: usize, now: u64) -> Option<Effect> {
        let result = self.settings_result(index)?;
        self.settings_ui.focused = false;
        self.keyboard.blur();
        if result & 0x8000 != 0 {
            if let Some(id) = self.installed_app(usize::from(result & 0x7fff)) {
                self.inspect_app(id, now);
            }
            return None;
        }
        let entry = model::ENTRIES.get(usize::from(result))?;
        if let Kind::Color(target) = entry.kind {
            return self.activate(Action::AppearanceColor(target), now);
        }
        if matches!(entry.kind, Kind::Account) {
            self.open_system_account(now);
            return None;
        }
        let destination = entry
            .destination()
            .unwrap_or_else(|| entry.page.map_or(Screen::Settings, Screen::Setting));
        self.navigate(destination, now);
        if entry.page == destination.settings_page()
            && let Some(r) = self.settings_entry_target(entry.key, now)
        {
            let viewport = self.settings_viewport(now);
            self.list_scroll
                .set_offset((r.y - viewport.y - 16).max(0), self.list_max());
        }
        None
    }
    pub(crate) fn settings_entry_action(&self, index: usize, shell: &Shell) -> Option<Action> {
        let e = model::ENTRIES.get(index)?;
        match e.kind {
            Kind::Info | Kind::Preview => None,
            Kind::Color(target) => Some(Action::AppearanceColor(target)),
            Kind::Account => Some(Action::Open(Modal::Account)),
            Kind::Link(a) => Some(a),
            Kind::Choice(a) => self.settings_ui.pending.is_none().then_some(a),
            Kind::Toggle(t) => {
                if self.settings_ui.pending.is_some() {
                    return None;
                }
                Some(match t {
                    Toggle::TerminalStartup => Action::TerminalStartup,
                    Toggle::Motion => Action::SystemPreference(Preference::ReducedMotion(
                        !self.prefers_reduced_motion(),
                    )),
                    Toggle::Contrast => {
                        Action::SystemPreference(Preference::HighContrast(!self.high_contrast))
                    }
                    Toggle::Clock => {
                        Action::SystemPreference(Preference::Hour24(!self.system.settings.hour_24))
                    }
                    Toggle::AssistantEnabled => {
                        Action::AssistantConfigure(gen_system::assistant::Preferences {
                            enabled: !self.assistant_snapshot().preferences.enabled,
                            ..self.assistant_snapshot().preferences
                        })
                    }
                    Toggle::AssistantVoice => {
                        Action::AssistantConfigure(gen_system::assistant::Preferences {
                            voice: !self.assistant_snapshot().preferences.voice,
                            ..self.assistant_snapshot().preferences
                        })
                    }
                    Toggle::Resource(r) => Action::Kill {
                        resource: r,
                        enabled: !shell.policy().killed(r),
                    },
                })
            }
            Kind::Slider(_) => None,
        }
    }
    pub(crate) fn save_system_preference(
        &mut self,
        preference: Preference,
        now: u64,
    ) -> Option<Effect> {
        if self.settings_ui.pending.is_some() {
            return None;
        }
        let mut value = self.system.settings;
        match preference {
            Preference::Language(v) => value.language = v,
            Preference::Keyboard(v) => value.keyboard = v,
            Preference::TimeZone(v) => value.timezone = v,
            Preference::Hour24(v) => value.hour_24 = v,
            Preference::ReducedMotion(v) => value.reduced_motion = v,
            Preference::HighContrast(v) => value.high_contrast = v,
            Preference::AutoLock(v) => value.auto_lock = v,
            Preference::Graphics(v) => value.graphics = v,
        }
        if value == self.system.settings {
            return None;
        }
        self.settings_ui.failed = false;
        if self.secure_storage {
            if self.system.phase != BootPhase::Ready {
                return None;
            }
            self.settings_ui.pending = Some(value);
            self.mark_dirty();
            return Some(Effect::System(gen_system::setup::Command::Save(value)));
        }
        self.system.settings = value;
        self.motion_preference = value.reduced_motion;
        self.high_contrast = value.high_contrast;
        self.keyboard.set_layout(value.keyboard);
        self.apply_motion_policy(now);
        self.system_changed();
        None
    }
    pub(crate) fn settings_acknowledged(&mut self, value: Settings) {
        if self.settings_ui.pending == Some(value) {
            self.settings_ui.pending = None;
            self.settings_ui.failed = false;
        }
    }
    pub(crate) fn settings_failed(&mut self) -> bool {
        if self.settings_ui.pending.take().is_none() {
            return false;
        }
        self.settings_ui.failed = true;
        self.mark_dirty();
        true
    }
    pub(super) fn settings_slider_track(
        &mut self,
        x: i32,
        y: i32,
        now: u64,
        fine_drag: bool,
    ) -> bool {
        let Some(mut press) = self.press else {
            return false;
        };
        let Some(Action::SettingsSlider(kind, _)) = press.action else {
            return false;
        };
        if !self.settings_screen().is_settings() || self.settings_blocked() {
            return false;
        }
        if press.axis == Axis::Vertical {
            return false;
        }
        if press.axis == Axis::Pending {
            let dx = x.saturating_sub(press.x).unsigned_abs();
            let dy = y.saturating_sub(press.y).unsigned_abs();
            // A vertical swipe belongs to the containing settings list. Lock
            // horizontal capture only after intent, then tolerate Y drift.
            let slop = if fine_drag {
                layout::slider::DRAG_SLOP
            } else {
                press.slop()
            };
            if dx <= slop || dx <= dy {
                return false;
            }
            press.axis = Axis::Horizontal;
        }
        let Some(slider) = self.settings_slider(kind, now) else {
            return false;
        };
        let value = slider.dragged_value(x, (press.x, press.y), press.slider_origin);
        self.apply_settings_slider(kind, value);
        press.moved = true;
        self.press = Some(press);
        self.mark_dirty();
        true
    }
    pub(super) fn apply_settings_slider(&mut self, kind: Slider, value: u8) -> bool {
        let value = value.min(kind.maximum());
        let mut visual = self.desktop.appearance();
        match kind {
            Slider::Brightness => self.desktop.set_brightness(value),
            Slider::Refraction => visual.glass = visual.glass.with_refraction(value),
            Slider::Transparency => visual.glass = visual.glass.with_transparency(value),
            Slider::GlassBorder => visual.glass = visual.glass.with_border(value),
            Slider::Concentration => visual.glass = visual.glass.with_concentration(value),
            Slider::Red | Slider::Green | Slider::Blue => {
                if self.settings_screen() != Screen::Setting(P::Color) || self.settings_blocked() {
                    return false;
                }
                let target = self.settings_ui.color_target;
                let channel = match kind {
                    Slider::Red => 0,
                    Slider::Green => 1,
                    _ => 2,
                };
                visual =
                    visual.with_color(target, visual.color(target).with_channel(channel, value));
            }
        }
        self.desktop.set_appearance(visual);
        true
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    #[test]
    fn public_indices_and_one_query_have_a_fixed_memory_budget() {
        let bytes = core::mem::size_of::<SettingsUi>();
        assert!(bytes <= 512, "settings metadata: {bytes} bytes");
        std::eprintln!(
            "SettingsUi={bytes}; UiState={}",
            core::mem::size_of::<UiState>()
        );
        std::eprintln!(
            "Settings catalogue={} entries, {} bytes of read-only records plus static strings",
            model::ENTRIES.len(),
            core::mem::size_of_val(model::ENTRIES)
        );
    }
    #[test]
    fn all_declared_pages_are_reachable_from_the_root_and_keys_are_unique() {
        let mut reached = [false; P::ALL.len()];
        for _ in 0..=P::ALL.len() {
            for e in model::ENTRIES {
                if e.page.is_some_and(|p| !reached[p as usize]) {
                    continue;
                }
                if let Some(Screen::Setting(p)) = e.destination() {
                    reached[p as usize] = true;
                }
            }
        }
        assert!(reached.into_iter().all(|v| v));
        for (i, e) in model::ENTRIES.iter().enumerate() {
            assert!(
                !model::ENTRIES[..i].iter().any(|other| other.key == e.key),
                "duplicate key: {}",
                e.key
            );
        }
        assert!(
            model::ENTRIES
                .iter()
                .filter(|entry| entry.searchable())
                .count()
                + gen_app_contract::APP_CAPACITY
                <= model::RESULT_CAPACITY
        );
        for entry in model::ENTRIES {
            assert_eq!(
                entry.searchable(),
                !matches!(
                    entry.kind,
                    Kind::Preview | Kind::Slider(Slider::Red | Slider::Green | Slider::Blue)
                )
            );
        }
    }
}
