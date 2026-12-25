//! Review the real vector family and its app surfaces, without large raster assets.
use gen_desktop::{Desktop, catalog::AppId, orbit::Item, preferences::MAX_BYTES};
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{
    Action, Canvas, Font, Modal, Rect, Renderer, Screen, UiState,
    app_icons::{self, Appearance, Identity},
};
use std::{io, path::Path};

pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    let mut c = Canvas::new(pixels, gen_ui::WIDTH, gen_ui::HEIGHT).expect("preview canvas");
    c.gradient(
        Rect::new(0, 0, 480, gen_ui::HEIGHT as i32),
        0,
        0x162c3b,
        0x0a1020,
        255,
    );
    c.text(24, 24, "OGEN / IDENTITÉS", Font::Heading, 0xf1f5fc);
    for (i, id) in AppId::ALL.into_iter().chain([AppId([42; 32])]).enumerate() {
        let x = 40 + (i % 2) as i32 * 240;
        let y = 90 + (i / 2) as i32 * 170;
        let identity = Identity::resolve(id, 0x8df3d0);
        app_icons::draw(
            &mut c,
            Rect::new(x, y, 96, 96),
            identity,
            Appearance::default(),
        );
        app_icons::draw(
            &mut c,
            Rect::new(x + 104, y + 22, 32, 32),
            identity,
            Appearance::default(),
        );
        app_icons::draw(
            &mut c,
            Rect::new(x + 110, y + 65, 18, 18),
            identity,
            Appearance::default(),
        );
        c.text(x, y + 111, id.name(), Font::Label, 0xf1f5fc);
    }
    super::save_frame(&dir.join("ui-40-app-identities.ppm"), pixels)?;

    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_status(status);
    ui.navigate(Screen::Applications, 1000);
    renderer.render(pixels, &mut ui, &shell, 1500);
    super::save_frame(&dir.join("ui-41-app-library.ppm"), pixels)?;
    ui.navigate(Screen::Home, 2000);
    let search = ui.launcher_layout(2300).search;
    super::tap(&mut ui, &shell, search, 2300);
    for c in "notes".chars() {
        ui.activate(Action::Character(c), 2300);
    }
    assert!(ui.search_active());
    assert_eq!(ui.query().as_str(), "notes");
    assert!(ui.local_search_count() > 0);
    renderer.render(pixels, &mut ui, &shell, 2800);
    super::save_frame(&dir.join("ui-42-app-search.ppm"), pixels)?;

    let mut desktop = Desktop::new();
    let folder = desktop.group_favorite(AppId::Notes, "Personnel").unwrap();
    for id in [AppId::Contacts, AppId::Phone, AppId::Messages] {
        desktop.place_shortcut(Item::App(id), Some(folder)).unwrap();
    }
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    ui.restore_preferences(&bytes[..n]).unwrap();
    ui.navigate(Screen::Applications, 3000);
    renderer.render(pixels, &mut ui, &shell, 3300);
    let index = ui
        .radial_items()
        .iter()
        .position(|item| *item == Some(Item::Folder(folder)))
        .expect("folder in root favorites");
    let target = ui.launcher_layout(3400).favorite(index);
    super::tap(&mut ui, &shell, target, 3400);
    assert_eq!(ui.radial_level(), Some(folder));
    assert!(!ui.search_visible());
    renderer.render(pixels, &mut ui, &shell, 3800);
    super::save_frame(&dir.join("ui-43-app-folder.ppm"), pixels)?;
    ui.open(Modal::AppMenu(AppId::Camera), 4000);
    renderer.render(pixels, &mut ui, &shell, 4500);
    super::save_frame(&dir.join("ui-44-app-menu.ppm"), pixels)?;
    ui.close(5000);
    renderer.render(pixels, &mut ui, &shell, 5500);
    ui.activate(Action::InspectApp(AppId::Camera), 6000);
    renderer.render(pixels, &mut ui, &shell, 6500);
    super::save_frame(&dir.join("ui-45-app-privacy.ppm"), pixels)?;
    ui.activate(Action::Contrast, 7000);
    ui.navigate(Screen::Applications, 7300);
    renderer.render(pixels, &mut ui, &shell, 7800);
    super::save_frame(&dir.join("ui-46-app-contrast.ppm"), pixels)?;
    Ok(())
}
