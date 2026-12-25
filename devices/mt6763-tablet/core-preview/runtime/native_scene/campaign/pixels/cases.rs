//! Pure fixture geometry, shared with the host's native-packet checks.
use gen_graphics::SceneFrame;
use gen_ui::{Canvas, Modal, Phase, UiState, typography::Font};

pub fn color(n: usize, changed: bool) -> u32 {
    const COLORS: [u32; 8] = [
        0xe04020, 0x20d050, 0x3050e0, 0xd0c030, 0xc030c0, 0x30c0d0, 0x604080, 0x804020,
    ];
    COLORS[(n + usize::from(changed) * 3) % COLORS.len()]
}

pub fn mixed(frame: &mut SceneFrame<'_>, interleaved: bool, changed: bool) {
    let mut canvas = Canvas::recording(frame, 480, 800).unwrap();
    let tile = |c: &mut Canvas<'_>, n: usize, glyph: bool| {
        let (x, y) = (20 + (n % 8) as i32 * 56, 40 + (n / 8) as i32 * 46);
        if glyph {
            c.text(
                x + 4,
                y + 4,
                if changed { "B8" } else { "A7" },
                Font::Body,
                0xffffff,
            );
        } else {
            c.rect(x, y, 50, 38, color(n, changed));
        }
    };
    if interleaved {
        for n in 0..128 {
            tile(&mut canvas, n, false);
            tile(&mut canvas, n, true);
        }
    } else {
        for glyph in [false, true] {
            for n in 0..128 {
                tile(&mut canvas, n, glyph);
            }
        }
    }
}

pub fn points(points: &mut [[u32; 2]; 512], translate: i32) {
    for n in 0..128 {
        let (x, y) = (
            20 + (n % 8) as i32 * 56 + translate,
            40 + (n / 8) as i32 * 46,
        );
        for (i, [dx, dy]) in [[44, 30], [7, 14], [12, 14], [24, 14]]
            .into_iter()
            .enumerate()
        {
            points[n * 4 + i] = [(16 + (x + dx) * 8 / 5) as u32, ((y + dy) * 8 / 5) as u32];
        }
    }
}

pub fn flat_points(points: &mut [[u32; 2]; 512], expected: &mut [u32; 512]) {
    self::points(points, 0);
    for n in 0..128 {
        // Three interior points and one point two logical pixels into the
        // six-pixel horizontal gap. A solid full-screen result must fail.
        let (x, y) = (72 + (n % 8) * 56, 70 + (n / 8) * 46);
        points[n * 4 + 3] = [(16 + x * 8 / 5) as u32, (y * 8 / 5) as u32];
        expected[n * 4..n * 4 + 3].fill(0xff00ff);
        expected[n * 4 + 3] = 0x102030;
    }
}

pub fn gesture(ui: &mut UiState, shell: &gen_shell::Shell, index: usize) -> u64 {
    match index {
        0 => {
            ui.pointer(400, 400, Phase::Down, shell, 1000);
            ui.pointer(260, 400, Phase::Move, shell, 1060);
            1060
        }
        1 => {
            ui.pointer(162, 400, Phase::Move, shell, 1090);
            1090
        }
        2 => {
            ui.pointer(80, 400, Phase::Up, shell, 1130);
            1190
        }
        3 => {
            ui.open(Modal::Controls, 2000);
            2100
        }
        _ => unreachable!("four public gesture positions"),
    }
}
