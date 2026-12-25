use gen_shell::Shell;
use gen_ui::{CACHE_PIXELS, Canvas, Font, PIXELS, Rect, Renderer, Screen, UiState};

#[test]
fn invalid_dimensions_are_rejected() {
    let mut pixels = [0; 12];
    assert!(Canvas::new(&mut pixels, 4, 4).is_none());
    assert!(Canvas::new(&mut pixels, usize::MAX, 2).is_none());
    assert!(Canvas::new(&mut pixels, 0, 4).is_none());
    assert!(Renderer::new(&mut pixels).is_none());
}

#[test]
fn a_reveal_clip_contains_every_primitive_and_empty_clips_draw_nothing() {
    let mut pixels = vec![0x112233; 64 * 64 + 1];
    pixels[64 * 64] = 0xdeadbeef;
    let clip = Rect::new(5, 8, 40, 19);
    {
        let mut c = Canvas::new(&mut pixels, 64, 64).unwrap();
        c.set_clip(clip);
        c.clear(0);
        c.copy(&[0x203040; 64 * 64]);
        c.rect(-100, -100, 500, 500, 0x445566);
        c.round_rect(Rect::new(-20, -20, 120, 120), 30, 0xffffff, 100);
        c.text(0, 5, "Control", Font::Title, 0xffffff);
        c.stroke_circle(12 * 256, 10 * 256, 15 * 256, 384, 0xffffff, 255);
        c.stroke_line((-256, 0), (64 * 256, 64 * 256), 384, 0xffffff, 255);
        c.halo((20, 20), 12, 16, 0xffffff, 100);
        c.glass(
            Rect::new(0, 0, 64, 64),
            20,
            &[0x253545; 64 * 64],
            0x081020,
            100,
        );
        c.offset_x = i32::MAX;
        c.offset_y = i32::MIN;
        c.circle(5, 10, 20, 0xffffff, 255);
        c.stroke_circle(12 * 256, 10 * 256, 15 * 256, 384, 0xffffff, 255);
        c.stroke_line((-256, 0), (64 * 256, 64 * 256), 384, 0xffffff, 255);
        c.halo((20, 20), 12, 16, 0xffffff, 100);
        c.set_clip(Rect::new(i32::MAX, i32::MIN, i32::MAX, i32::MAX));
        c.clear(0xffffff);
        c.copy(&[0; 64 * 64]);
    }
    for (i, p) in pixels[..64 * 64].iter().enumerate() {
        if !clip.contains((i % 64) as i32, (i / 64) as i32) {
            assert_eq!(*p, 0x112233);
        }
    }
    assert_ne!(pixels[10 * 64 + 10], 0x112233);
    assert_eq!(pixels[64 * 64], 0xdeadbeef);
}

#[test]
fn clipping_does_not_touch_guard_pixels_even_with_extreme_coordinates() {
    let mut pixels = [0x12345678; 18];
    {
        let mut canvas = Canvas::new(&mut pixels[1..17], 4, 4).unwrap();
        canvas.rect(-2, -2, 4, 4, 0xFF);
        canvas.rect(i32::MAX, i32::MAX, u32::MAX, u32::MAX, 0);
        canvas.text(i32::MIN, i32::MAX, "Écriture", Font::Hero, 0);
        canvas.centered(
            Rect::new(i32::MAX, i32::MIN, i32::MAX, i32::MIN),
            "É",
            Font::Body,
            0,
        );
        canvas.text(-5, -5, "Clipping", Font::Body, 0xAA);
        canvas.round_rect(Rect::new(i32::MIN, -5, i32::MAX, 30), i32::MAX, 0xff00, 160);
        canvas.glass(
            Rect::new(i32::MAX, i32::MAX, i32::MAX, i32::MAX),
            i32::MAX,
            &[0; 16],
            0,
            160,
        );
        canvas.circle(i32::MIN, i32::MIN, 4096, 0, 255);
        canvas.stroke_circle(i32::MIN, i32::MAX, i32::MAX, 384, 0xffffff, 255);
        canvas.stroke_line((i32::MIN, i32::MAX), (0, 0), 384, 0xffffff, 255);
        canvas.halo((i32::MIN, i32::MAX), i32::MAX, 64, 0xffffff, 255);
        canvas.line(-8192, -8192, 8192, 8192, 0xffffff, 180);
        for (x, y) in [(i32::MIN, i32::MAX), (i32::MAX, i32::MIN)] {
            canvas.reset_clip();
            canvas.offset_x = x;
            canvas.offset_y = y;
            canvas.clip_content(Rect::new(0, 0, i32::MIN, i32::MIN));
            assert!(canvas.clip().w == 0 || canvas.clip().h == 0);
            canvas.clear(0xabcdef);
        }
    }
    assert_eq!(pixels[0], 0x12345678);
    assert_eq!(pixels[17], 0x12345678);
}

#[test]
fn framebuffer_reflects_real_policy_transitions() {
    let mut shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(
        gen_ui::Action::InspectPermission(
            gen_desktop::catalog::AppId::Atlas,
            gen_policy::Resource::LocationPrecise,
        ),
        0,
    );
    let mut cache = vec![0; CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut pixels = vec![0; PIXELS + 1];
    pixels[PIXELS] = 0xDEADBEEF;
    let initial_events = shell.policy().audit().len();
    assert!(renderer.render(&mut pixels, &mut ui, &shell, 300));
    assert_eq!(shell.policy().audit().len(), initial_events);
    let locked = pixels.clone();
    let mut out = String::new();
    shell.execute("unlock", 0, &mut out).unwrap();
    shell.execute("allow once 60", 0, &mut out).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 300);
    assert!(
        pixels != locked,
        "unlock/grant must change the permission view"
    );
    let allowed = pixels.clone();
    shell.execute("try", 1, &mut out).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    assert!(
        pixels != allowed,
        "consuming a one-shot permission must change its status"
    );
    assert_eq!(pixels[PIXELS], 0xDEADBEEF);
}

#[test]
fn untrusted_widget_values_cannot_draw_outside_their_card() {
    use gen_desktop::{
        data::Field,
        widgets::{CAPACITY, Plan, Widget},
    };
    use gen_policy::App;
    let mut shell = Shell::new();
    shell.execute("unlock", 1, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.navigate(Screen::Widgets, 0);
    let mut cache = vec![0; CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut pixels = vec![0; PIXELS];
    for (field, kind, small, large) in [
        (
            Field::NoteCount,
            1,
            0i64.to_le_bytes().to_vec(),
            i64::MIN.to_le_bytes().to_vec(),
        ),
        (Field::NotePreview, 0, b"short".to_vec(), vec![b'W'; 80]),
    ] {
        shell.widget_share(field, true, 1).unwrap();
        let mut items = [None; CAPACITY];
        items[0] = Some(Widget::new(field, 0));
        ui.apply_widget_plan(Plan { version: 1, items }).unwrap();
        let publish = |shell: &mut Shell, value: &[u8]| {
            let mut bytes = b"GDS1".to_vec();
            bytes.extend_from_slice(&(field.builtin_index().unwrap() as u16).to_le_bytes());
            bytes.extend_from_slice(&[kind, 0]);
            bytes.extend_from_slice(&60u32.to_le_bytes());
            bytes.extend_from_slice(value);
            shell.publish_widget(App::Notes, &bytes, 1).unwrap();
        };
        publish(&mut shell, &small);
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
        let before = pixels.clone();
        publish(&mut shell, &large);
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
        for (i, (old, new)) in before.iter().zip(&pixels).enumerate() {
            let x = (i % 480) as i32;
            let y = (i / 480) as i32;
            if !Rect::new(24, 206, 210, 144).contains(x, y) {
                assert_eq!(old, new, "widget escaped at {x},{y}");
            }
        }
    }
}
