//! Lifecycle fixtures explicitly mount communication owners in their native
//! subroute. Public catalogue shortcuts instead open each tab's landing page.
use gen_app_contract::{
    AppId,
    communication::{Route, Tab},
};
use gen_ui::Action;
pub fn native_action(id: AppId) -> Action {
    Tab::ALL
        .into_iter()
        .find(|tab| tab.application() == id)
        .map_or(Action::Launch(id), |tab| {
            Action::CommunicationRoute(Route::native(tab))
        })
}
