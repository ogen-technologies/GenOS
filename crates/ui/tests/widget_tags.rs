use gen_desktop::{
    Handedness,
    data::Field,
    widgets::{Tags, tags},
};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{
    Action, Modal, Phase, Screen, UiState,
    layout::{
        self,
        widget_editor::{EditorLayout, TagsLayout},
    },
    search_layout::TagScope,
};
fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut a = vec![Command::EMPTY; MAX_COMMANDS];
    let mut f = SceneFrame::new(&mut a, now);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut f, ui, shell, now, 4);
    assert!(f.commands().is_ok());
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
}
fn tap(ui: &mut UiState, shell: &Shell, r: gen_ui::Rect, now: u64) {
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20);
}
fn input(ui: &mut UiState, text: &str, now: u64) {
    for (i, c) in text.chars().enumerate() {
        ui.key(KeyCode::Character(c), now + i as u64);
    }
}
// Editing and preference restoration retain two complete states. Allocate
// these fixture owners once, outside all rendering/gesture measurements.
fn fixture() -> (Shell, Box<UiState>) {
    let shell = Shell::new();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    let mut plan = ui.desktop().widgets().plan();
    for (i, words) in [["temps", "système"], ["santé", "pro"], ["pro", "travail"]]
        .into_iter()
        .enumerate()
    {
        let mut t = Tags::EMPTY;
        for word in words {
            t.add(word).unwrap();
        }
        plan.items[i].as_mut().unwrap().tags = t;
    }
    ui.apply_widget_plan(plan).unwrap();
    ui.navigate(Screen::Widgets, 1);
    frame(&mut ui, &shell, 100);
    (shell, ui)
}

fn tag_marks(ui: &mut UiState, shell: &Shell, now: u64, area: gen_ui::Rect) -> usize {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut f = SceneFrame::new(&mut arena, now);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut f, ui, shell, now, 4);
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
    let mut expected = [Command::EMPTY; 1];
    let mut reference = SceneFrame::new(&mut expected, 0);
    gen_ui::Canvas::recording(&mut reference, gen_ui::WIDTH, gen_ui::HEIGHT)
        .unwrap()
        .text(0, 0, "#", gen_ui::Font::Label, 0xffffff);
    let Command::Draw(glyph) = reference.commands().unwrap()[0] else {
        panic!("glyph")
    };
    let hash = glyph.parameters[0];
    f.commands().unwrap().iter().filter(|command| {
        matches!(command, Command::Draw(d)
            if d.primitive == gen_graphics::Primitive::Glyph && d.parameters[0] == hash
            && d.alpha > 0 && d.bounds.intersection(area).w > 0 && d.bounds.intersection(area).h > 0)
    }).count()
}

#[test]
fn outgoing_tags_remain_drawn_after_their_actions_are_disabled() {
    for hand in Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 150);
        ui.activate(Action::ReducedMotion, 150);
        ui.activate(Action::EditWidget(0), 200);
        frame(&mut ui, &shell, 600);
        ui.activate(Action::EditWidgetTags, 700);
        let l = TagsLayout::new(hand);
        assert_eq!(tag_marks(&mut ui, &shell, 1100, l.selected(0, hand)), 1);
        assert_eq!(tag_marks(&mut ui, &shell, 1100, l.suggestion(0, hand)), 1);
        ui.activate(Action::FinishWidgetTags, 1200);
        assert!(!ui.widget_tags_editing());
        assert!(ui.widget_tag_remove_action(0).is_none());
        assert!(ui.widget_tag_choice(0, TagScope::Editor).is_none());
        assert_eq!(tag_marks(&mut ui, &shell, 1200, l.selected(0, hand)), 1);
        assert_eq!(tag_marks(&mut ui, &shell, 1240, l.suggestion(0, hand)), 1);
    }
}

#[test]
fn covering_the_tag_editor_preserves_its_display_and_draft_without_enabling_actions() {
    for hand in Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 150);
        ui.activate(Action::EditWidget(0), 200);
        ui.activate(Action::EditWidgetTags, 300);
        input(&mut ui, "sa", 400);
        let stale = ui.widget_tag_choice(0, TagScope::Editor).unwrap().1;
        let l = TagsLayout::new(hand);
        assert_eq!(tag_marks(&mut ui, &shell, 700, l.selected(0, hand)), 1);
        ui.open(Modal::Controls, 800);
        assert!(!ui.widget_tags_editing());
        assert!(ui.widget_tag_remove_action(0).is_none());
        ui.activate(stale, 810);
        assert_eq!(ui.desktop().widgets().items()[0].unwrap().tags.len(), 2);
        assert_eq!(tag_marks(&mut ui, &shell, 850, l.selected(0, hand)), 1);
        assert_eq!(tag_marks(&mut ui, &shell, 850, l.suggestion(0, hand)), 1);
        ui.close(900);
        frame(&mut ui, &shell, 1300);
        assert!(ui.widget_tags_editing());
        assert_eq!(ui.query().as_str(), "sa");
    }
}

#[test]
fn editing_tags_from_a_filtered_result_never_replaces_the_search_query_projection() {
    let (shell, mut ui) = fixture();
    ui.open_search(200);
    input(&mut ui, "pro", 300);
    frame(&mut ui, &shell, 500);
    assert_eq!(ui.local_search_count(), 2);
    let result = ui.search_layout(500).result(0, 2);
    tap(&mut ui, &shell, result, 600);
    assert_eq!(ui.modal(), Some(Modal::WidgetEditor(Some(1))));
    ui.activate(Action::EditWidgetTags, 700);
    input(&mut ui, "tem", 800);
    assert_eq!(ui.query().as_str(), "tem");
    assert_eq!(
        ui.local_search_count(),
        2,
        "a tag draft is not the launcher's query"
    );
    ui.activate(Action::FinishWidgetTags, 900);
    ui.close(1000);
    frame(&mut ui, &shell, 1400);
    assert!(ui.search_active());
    assert_eq!(ui.query().as_str(), "pro");
    assert_eq!(ui.local_search_count(), 2);
}

#[test]
fn controls_keep_the_tag_search_field_and_suggestions_in_their_read_only_source() {
    let (shell, mut ui) = fixture();
    ui.open_search(200);
    input(&mut ui, "sa", 300);
    let area = ui.search_layout(700).tag_completion(0);
    assert_eq!(tag_marks(&mut ui, &shell, 700, area), 1);
    let stale = ui.widget_tag_choice(0, TagScope::Search).unwrap().1;
    ui.open(Modal::Controls, 800);
    assert!(!ui.search_active());
    ui.activate(stale, 810);
    assert_eq!(ui.query().as_str(), "sa");
    assert_eq!(tag_marks(&mut ui, &shell, 850, area), 1);
}

#[test]
fn tag_search_completion_fades_with_the_field_instead_of_disappearing_on_close() {
    let (shell, mut ui) = fixture();
    ui.activate(Action::ReducedMotion, 150);
    ui.open_search(200);
    input(&mut ui, "sa", 700);
    let area = ui.search_layout(1100).tag_completion(0);
    assert_eq!(tag_marks(&mut ui, &shell, 1100, area), 1);
    ui.activate(Action::CloseSearch, 1200);
    assert!(!ui.search_active());
    assert!(ui.widget_tag_choice(0, TagScope::Search).is_none());
    assert_eq!(tag_marks(&mut ui, &shell, 1200, area), 1);
    frame(&mut ui, &shell, 1600);
    assert!(!ui.search_visible());
    assert_eq!(tag_marks(&mut ui, &shell, 1600, area), 0);
}

#[test]
fn an_empty_tag_add_button_has_no_action_and_typing_enables_the_same_target() {
    for hand in Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 150);
        ui.activate(Action::EditWidget(0), 200);
        ui.activate(Action::EditWidgetTags, 300);
        let r = TagsLayout::new(hand).add;
        let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
        assert_eq!(layout::hit_at(&ui, &shell, x, y, 700), None);
        input(&mut ui, "pro", 800);
        assert_eq!(
            layout::hit_at(&ui, &shell, x, y, 900),
            Some(Action::AddWidgetTag)
        );
        tap(&mut ui, &shell, r, 900);
        assert!(
            ui.desktop().widgets().items()[0]
                .unwrap()
                .tags
                .contains("pro")
        );
        assert_eq!(layout::hit_at(&ui, &shell, x, y, 1000), None);
    }
}

#[test]
fn revocation_erases_the_tag_draft_and_keyboard_without_changing_committed_tags() {
    let (shell, mut ui) = fixture();
    ui.activate(Action::EditWidget(0), 200);
    ui.activate(Action::EditWidgetTags, 300);
    input(&mut ui, "sa", 400);
    let stale = ui.widget_tag_choice(0, TagScope::Editor).unwrap().1;
    let tags = ui.desktop().widgets().items()[0].unwrap().tags;
    ui.revoke_private_content(500);
    assert!(!ui.widget_tags_editing());
    assert_eq!(ui.widget_tags_progress(500), 0);
    assert!(ui.query().as_str().is_empty());
    assert!(!ui.keyboard().focused());
    ui.activate(stale, 510);
    frame(&mut ui, &shell, 600);
    assert_eq!(ui.desktop().widgets().items()[0].unwrap().tags, tags);
}

#[test]
fn creation_allows_multiple_tags_completion_removal_and_preference_restoration() {
    for hand in Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 150);
        ui.activate(Action::AddWidget(Field::NoteCount), 200);
        assert_eq!(ui.modal(), Some(Modal::WidgetEditor(Some(3))));
        let main = EditorLayout::new(gen_ui::HEIGHT as i32, 1);
        let (x, y) = (main.tags(false).x + 20, main.tags(false).y + 22);
        assert_eq!(
            layout::hit_at(&ui, &shell, x, y, 300),
            Some(Action::EditWidgetTags)
        );
        tap(&mut ui, &shell, main.tags(false), 300);
        assert!(ui.widget_tags_editing() && ui.keyboard().focused());
        input(&mut ui, "Santé pro", 400);
        ui.key(KeyCode::Enter, 450);
        assert!(
            ui.desktop().widgets().items()[3]
                .unwrap()
                .tags
                .contains("sante")
        );
        assert!(
            ui.desktop().widgets().items()[3]
                .unwrap()
                .tags
                .contains("pro")
        );
        input(&mut ui, "te", 500);
        let (reference, action) = ui.widget_tag_choice(0, TagScope::Editor).unwrap();
        assert_eq!(ui.widget_tag_word(reference), Some("temps"));
        let tags_layout = TagsLayout::new(hand);
        let r = tags_layout.suggestion(0, hand);
        let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
        assert_eq!(layout::hit_at(&ui, &shell, x, y, 520), Some(action));
        tap(&mut ui, &shell, r, 520);
        assert!(ui.query().as_str().is_empty());
        assert_eq!(ui.desktop().widgets().items()[3].unwrap().tags.len(), 3);
        tap(&mut ui, &shell, tags_layout.selected(1, hand), 600);
        assert!(
            !ui.desktop().widgets().items()[3]
                .unwrap()
                .tags
                .contains("pro")
        );
        tap(&mut ui, &shell, tags_layout.back, 700);
        assert!(!ui.widget_tags_editing());
        assert_eq!(ui.modal(), Some(Modal::WidgetEditor(Some(3))));
        let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
        let n = ui.encode_preferences(&mut bytes);
        let mut restored = Box::new(UiState::new());
        restored.restore_preferences(&bytes[..n]).unwrap();
        assert_eq!(
            restored.desktop().widgets().plan(),
            ui.desktop().widgets().plan()
        );
    }
}

#[test]
fn supervision_filters_only_by_combined_tags_and_completes_without_opening_a_widget() {
    let (shell, mut ui) = fixture();
    ui.open_search(200);
    assert_eq!(
        ui.local_search_count(),
        0,
        "empty query preserves original board"
    );
    assert!(ui.widget_tag_choice(0, TagScope::Search).is_some());
    input(&mut ui, "SAN", 300);
    assert_eq!(ui.local_search_count(), 1);
    let (reference, action) = ui.widget_tag_choice(0, TagScope::Search).unwrap();
    assert_eq!(ui.widget_tag_word(reference), Some("santé"));
    let r = ui.search_layout(400).tag_completion(0);
    tap(&mut ui, &shell, r, 400);
    assert_eq!(ui.query().as_str(), "santé ");
    assert_eq!(ui.modal(), None);
    assert_ne!(
        action,
        ui.widget_tag_choice(0, TagScope::Search).unwrap().1,
        "new generation after a completion"
    );
    input(&mut ui, "pr", 500);
    assert_eq!(ui.local_search_count(), 1);
    let r = ui.search_layout(600).tag_completion(0);
    tap(&mut ui, &shell, r, 600);
    assert_eq!(ui.query().as_str(), "santé pro ");
    assert_eq!(ui.local_search_count(), 1);
    assert!(ui.search_layout(600).widget_results);
    for _ in 0..ui.query().as_str().chars().count() {
        ui.key(KeyCode::Backspace, 650);
    }
    input(&mut ui, "Temps de session", 700);
    assert_eq!(ui.local_search_count(), 0, "labels are not tags");
    ui.activate(
        Action::SearchMode(gen_desktop::search::Mode::Assistant),
        800,
    );
    assert_eq!(ui.search_mode(), gen_desktop::search::Mode::Simple);
    assert_eq!(
        ui.activate(Action::ExternalSearch, 801),
        None,
        "tag filters never leave the device"
    );
}

#[test]
fn duplicates_overflow_and_stale_suggestions_do_not_mutate_tags_or_other_widgets() {
    let (shell, mut ui) = fixture();
    ui.activate(Action::EditWidget(0), 200);
    ui.activate(Action::EditWidgetTags, 300);
    input(&mut ui, "TEMPS", 400);
    ui.activate(Action::AddWidgetTag, 420);
    assert_eq!(ui.desktop().widgets().items()[0].unwrap().tags.len(), 2);
    ui.key(KeyCode::Backspace, 430); // A draft remains editable after rejection.
    let old = ui.widget_tag_remove_action(0).unwrap();
    let mut p = ui.desktop().widgets().plan();
    p.items[0].as_mut().unwrap().tags.remove(0);
    ui.apply_widget_plan(p).unwrap();
    ui.activate(old, 500);
    assert!(
        ui.desktop().widgets().items()[0]
            .unwrap()
            .tags
            .contains("système")
    );
    frame(&mut ui, &shell, 550);
    ui.activate(Action::FinishWidgetTags, 600);
    ui.open_search(700);
    let old = ui.widget_tag_choice(0, TagScope::Search).unwrap().1;
    input(&mut ui, "introuvable", 800);
    ui.activate(old, 820);
    assert_eq!(ui.query().as_str(), "introuvable");
    ui.clear_private_view(900);
    assert!(!ui.widget_tags_editing());
    assert_eq!(ui.widget_tags_progress(900), 0);
    assert!(ui.widget_tag_choice(0, TagScope::Search).is_none());
    assert_eq!(tags::COMPLETIONS, 4);
}

#[test]
fn completion_replaces_the_word_at_the_caret_and_input_taps_tolerate_jitter() {
    let (shell, mut ui) = fixture();
    ui.open_search(200);
    input(&mut ui, "sa pro", 300);
    for _ in 0..4 {
        ui.key(KeyCode::Left, 400);
    }
    assert_eq!(ui.query().cursor(), 2);
    let (_, action) = ui.widget_tag_choice(0, TagScope::Search).unwrap();
    ui.activate(action, 500);
    assert_eq!(ui.query().as_str(), "santé pro");
    assert_eq!(ui.query().cursor(), 7);
    ui.close(600);
    frame(&mut ui, &shell, 900);
    ui.close(910);
    ui.activate(Action::EditWidget(0), 1000);
    ui.activate(Action::EditWidgetTags, 1100);
    input(&mut ui, "été", 1200);
    let l = TagsLayout::new(ui.handedness());
    ui.pointer(l.text.x + 1, l.text.y + 12, Phase::Down, &shell, 1300);
    ui.pointer(l.text.x + 2, l.text.y + 12, Phase::Up, &shell, 1320);
    assert_eq!(ui.query().cursor(), 0);
    ui.activate(Action::EditWidgetTags, 1400);
    assert_eq!(
        ui.query().as_str(),
        "été",
        "opening twice does not erase a draft"
    );
}

#[test]
fn tag_page_morph_reverses_from_its_current_pose_and_returns_to_idle() {
    let (shell, mut ui) = fixture();
    ui.activate(Action::ReducedMotion, 200);
    ui.activate(Action::EditWidget(0), 300);
    frame(&mut ui, &shell, 700);
    ui.activate(Action::EditWidgetTags, 800);
    assert_eq!(ui.widget_tags_progress(800), 0);
    let before = ui.widget_tags_progress(840);
    assert!((1..1024).contains(&before));
    ui.activate(Action::FinishWidgetTags, 840);
    assert_eq!(ui.widget_tags_progress(840), before);
    let before = ui.widget_tags_progress(860);
    ui.activate(Action::EditWidgetTags, 860);
    assert_eq!(ui.widget_tags_progress(860), before);
    frame(&mut ui, &shell, 1200);
    assert_eq!(ui.widget_tags_progress(1200), 1024);
    ui.activate(Action::FinishWidgetTags, 1300);
    frame(&mut ui, &shell, 1800);
    assert_eq!(ui.widget_tags_progress(1800), 0);
    frame(&mut ui, &shell, 4000);
    assert!(!ui.needs_frame(4016));
}

#[test]
fn the_tag_owner_renders_the_shared_keyboard_and_accepts_its_touch_keys() {
    let (shell, mut ui) = fixture();
    ui.activate(Action::EditWidget(0), 200);
    ui.activate(Action::EditWidgetTags, 300);
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut f = SceneFrame::new(&mut arena, 700);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut f, &mut ui, &shell, 700, 4);
    let letters=f.commands().unwrap().iter().filter(|cmd|matches!(cmd,Command::Draw(d) if d.primitive==gen_graphics::Primitive::Glyph && d.bounds.intersection(gen_ui::keyboard::layout::PANEL).h>0)).count();
    assert!(
        letters >= 26,
        "the text owner must paint its keyboard: {letters} glyphs"
    );
    let y = gen_ui::keyboard::layout::ROW_Y + 28;
    ui.pointer(24, y, Phase::Down, &shell, 800);
    ui.pointer(24, y, Phase::Up, &shell, 820);
    assert_eq!(ui.query().as_str().chars().count(), 1);
}
