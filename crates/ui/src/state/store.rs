//! Presentation ownership for asynchronous store responses.
use super::*;
use gen_app_contract::store::{Availability, Catalogue, Intent, Listing, PackageReview};

impl UiState {
    pub fn store_listing(&self) -> Option<&Listing> {
        self.store.items.get(self.store_selection?)?.as_ref()
    }
    pub fn store_availability(&self, listing: &Listing) -> Availability {
        listing.availability(
            self.catalog_item(listing.id)
                .map(|item| (item.version, item.route_owner.artifact)),
        )
    }
    pub(crate) fn store_detail_action(&self, secondary: bool) -> Option<Action> {
        let item = self.store_listing()?;
        let installed = self.catalog_item(item.id);
        if secondary {
            return installed
                .filter(|app| app.removable)
                .map(|_| Action::Open(Modal::ConfirmUninstall(item.id)));
        }
        match self.store_availability(item) {
            Availability::Installable | Availability::UpdateAvailable { .. } => {
                Some(Action::Store(Intent::Download(self.store_selection?)))
            }
            Availability::Installed { .. } => Some(Action::Launch(item.id)),
            Availability::Conflict { .. } => None,
        }
    }
    pub fn store_layout(&self) -> layout::store::StoreLayout {
        layout::store::StoreLayout::new(
            crate::WIDTH as i32,
            crate::HEIGHT as i32,
            self.handedness(),
        )
    }
    pub fn store_request_id(&self) -> u64 {
        self.store_request_id
    }
    pub(crate) fn store_has_next(&self) -> bool {
        self.store.next.is_some()
            || self
                .store
                .items
                .get((self.store_page + 1) * self.store_layout().rows)
                .is_some_and(Option::is_some)
    }
    pub(super) fn request_store(&mut self, intent: Intent, now: u64) -> Option<Effect> {
        if self.store_busy {
            return None;
        }
        if !self.secure_storage {
            self.notify("Magasin indisponible dans cette session.", now);
            return None;
        }
        match intent {
            Intent::Refresh => {
                if self.modal != Some(Modal::Store) {
                    self.open(Modal::Store, now);
                }
            }
            Intent::Next => {
                if self.modal != Some(Modal::Store) {
                    return None;
                }
                if self
                    .store
                    .items
                    .get((self.store_page + 1) * self.store_layout().rows)
                    .is_some_and(Option::is_some)
                {
                    self.store_page += 1;
                    self.redraw_overlay();
                    return None;
                }
                self.store.next?;
            }
            Intent::Select(index) => {
                if self.modal != Some(Modal::Store)
                    || self.store.items.get(index).is_none_or(Option::is_none)
                {
                    return None;
                }
                self.store_selection = Some(index);
                self.package_review = None;
                self.open(Modal::PackageReview, now);
                return None;
            }
            Intent::Download(index) => {
                if self.modal != Some(Modal::PackageReview)
                    || self.package_review.is_some()
                    || self.store_selection != Some(index)
                    || !self.store_listing().is_some_and(|item| {
                        matches!(
                            self.store_availability(item),
                            Availability::Installable | Availability::UpdateAvailable { .. }
                        )
                    })
                {
                    return None;
                }
            }
            Intent::ApprovePublisher | Intent::Install => {
                let review = self.package_review.as_ref()?;
                if self.modal != Some(Modal::PackageReview)
                    || (intent == Intent::Install) != review.trusted
                {
                    return None;
                }
            }
        }
        self.store_request_id = self.store_request_id.checked_add(1)?;
        self.store_pending = Some(intent);
        self.store_busy = true;
        self.redraw_overlay();
        Some(Effect::Store(intent))
    }
    fn accepts_store_response(&self) -> bool {
        self.store_visible() && (!self.closing || self.modal == Some(Modal::Controls))
    }
    pub fn store_catalogue(&mut self, request: u64, page: Catalogue, now: u64) {
        if request != self.store_request_id
            || !self.accepts_store_response()
            || !matches!(
                self.store_pending,
                Some(Intent::Refresh | Intent::Next | Intent::Install)
            )
        {
            return;
        }
        self.store_pending = None;
        self.store_busy = false;
        if self.modal == Some(Modal::PackageReview) {
            self.restore_parent(now);
        }
        if self.covered_modal() == Some(Modal::PackageReview) {
            self.navigation.cover_store();
        }
        self.store = page;
        self.store_page = 0;
        self.invalidate();
    }
    pub fn store_busy(&mut self, request: u64, busy: bool, _now: u64) {
        if request == self.store_request_id
            && self.accepts_store_response()
            && self.store_pending.is_some()
        {
            self.store_busy = busy;
            self.system_changed();
        }
    }
    pub fn store_review(&mut self, request: u64, review: PackageReview, now: u64) {
        if request != self.store_request_id
            || !self.accepts_store_response()
            || !matches!(
                self.store_pending,
                Some(Intent::Download(_) | Intent::ApprovePublisher)
            )
        {
            return;
        }
        self.package_review = Some(review);
        self.store_pending = None;
        self.store_busy = false;
        if self.modal == Some(Modal::Controls) {
            self.navigation.cover_review();
            self.system_changed();
        } else {
            self.open(Modal::PackageReview, now);
            self.system_changed();
        }
    }
}
