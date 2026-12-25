use super::*;
use crate::layout::ListLayout;

impl UiState {
    pub fn list_scroll_offset(&self) -> i32 {
        self.list_scroll.offset()
    }
    pub(crate) fn list_layout(&self) -> Option<ListLayout> {
        if layout::desktop::ENABLED && !self.settings_blocked() {
            return Some(ListLayout {
                viewport: self.settings_viewport(self.last_frame),
                row_height: layout::settings::ROW_HEIGHT,
            });
        }
        match self.modal {
            Some(Modal::Notifications) => Some(self.notification_list_layout()),
            Some(Modal::PackageReview) => Some(self.store_layout().permissions),
            Some(Modal::OrbitEditor) if !self.orbit_naming() => Some(layout::orbit::LIST),
            Some(
                Modal::InstalledApps
                | Modal::DataSharing
                | Modal::AppFields(_)
                | Modal::WidgetEditor(None),
            ) => Some(ListLayout::PANEL),
            None if self.screen == Screen::Activity => Some(ListLayout::ACTIVITY),
            None if self.screen.is_settings() => Some(ListLayout {
                viewport: self.settings_viewport(self.last_frame),
                row_height: layout::settings::ROW_HEIGHT,
            }),
            _ => None,
        }
    }
    pub(crate) fn list_count(&self) -> usize {
        match self.modal {
            Some(Modal::Notifications) => self.notification_list_count(),
            Some(Modal::PackageReview) => self.package_review.as_ref().map_or(0, |r| {
                Resource::ALL
                    .iter()
                    .filter(|p| r.manifest.permissions.contains(**p))
                    .count()
                    .div_ceil(self.store_layout().permission_columns)
            }),
            Some(Modal::OrbitEditor) => (0..gen_app_contract::APP_CAPACITY + 2)
                .take_while(|i| self.orbit_row_action(*i).is_some())
                .count(),
            Some(Modal::InstalledApps) => self.app_count(),
            Some(Modal::DataSharing | Modal::WidgetEditor(None)) => Field::COUNT + self.field_count,
            Some(Modal::AppFields(id)) => self.catalog_item(id).map_or(0, |r| r.fields as usize),
            None if self.screen == Screen::Activity => self.audit_count,
            None if self.screen.is_settings() => (self.settings_content_height(self.screen)
                as usize)
                .div_ceil(layout::settings::ROW_HEIGHT as usize),
            _ => 0,
        }
    }
    pub(crate) fn list_max(&self) -> i32 {
        self.list_max_at(self.last_frame)
    }
    pub(crate) fn list_max_at(&self, now: u64) -> i32 {
        if !self.settings_blocked() && self.settings_screen().is_settings() {
            return (self.settings_content_height(self.settings_screen())
                - self.settings_viewport(now).h)
                .max(0);
        }
        self.list_layout()
            .map_or(0, |list| list.max(self.list_count()))
    }
    pub(crate) fn list_origin(&self, x: i32, y: i32) -> bool {
        self.list_layout()
            .is_some_and(|l| l.viewport.contains(x, y))
    }
    pub(crate) fn list_index(&self, x: i32, y: i32) -> Option<usize> {
        self.list_layout()?
            .index(self.list_count(), self.list_scroll_offset(), x, y)
    }
    pub(crate) fn installed_app(&self, index: usize) -> Option<AppId> {
        self.privacy.order.get(index).copied().flatten()
    }
}
