use gen_desktop::Handedness;
use gen_shell::Shell;
use gen_ui::{Action, Screen, UiState, layout};

#[test]
fn lock_header_closes_the_missing_clock_gap_in_both_hands() {
    for hand in Handedness::ALL {
        let full = gen_ui::controls_layout::HeaderLayout::new(480, hand);
        let compact = full.without_clock();
        assert_eq!(compact.clock.w, 0);
        assert_eq!(compact.logo, full.logo);
        let gap = if hand.mirrored() {
            compact.logo.x - compact.battery.x - compact.battery.w
        } else {
            compact.battery.x - compact.logo.x - compact.logo.w
        };
        assert_eq!(gap, 12);
        assert_eq!(
            compact.battery.y + compact.battery.h / 2,
            compact.logo.y + compact.logo.h / 2
        );
    }
}
#[test]
fn shared_back_is_outermost_and_hit_matches_the_handed_view() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        let mut ui = UiState::new();
        ui.activate(Action::Handedness(hand), 0);
        ui.activate(Action::ReducedMotion, 0);
        for screen in [Screen::DeviceInfo, Screen::Privacy, Screen::DeviceSettings] {
            ui.navigate(screen, 1000);
            let back = layout::back(&ui);
            let title = layout::navigation::title(layout::navigation::PAGE_ROW, hand);
            let overlap = back.intersection(title);
            assert!(overlap.w == 0 || overlap.h == 0);
            assert_eq!(
                layout::hit_at(&ui, &shell, back.x + back.w / 2, back.y + back.h / 2, 1400),
                Some(Action::Close)
            );
            assert_eq!(back.x, if hand.mirrored() { 24 } else { 408 });
        }
        for screen in [Screen::Applications, Screen::Widgets] {
            ui.navigate(screen, 1500);
            let l = ui.launcher_layout(1600);
            assert!(l.search.y + l.search.h < l.clock.y);
        }
        let setup = layout::setup::back(hand);
        assert_eq!(
            setup,
            layout::navigation::back(layout::navigation::SETUP_ROW, hand)
        );
        let app = layout::application::AppLayout::new(800, Default::default());
        let back = app.close(hand).unwrap();
        assert!(if hand.mirrored() {
            back.x < 240
        } else {
            back.x > 240
        });
    }
}
