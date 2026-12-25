//! Built-in identities reuse the original SVG family and its immutable atlas.
//! An unknown package keeps its deterministic, non-authoritative constellation.
use super::geometry::Geometry;
use crate::{
    Canvas,
    icons::{self, Icon},
};

pub(super) struct Colors {
    pub light: u32,
    pub accent: u32,
}

pub(super) fn draw(c: &mut Canvas<'_>, g: Geometry, symbol: Option<Icon>, seed: u32, p: Colors) {
    let Some(icon) = symbol else {
        return installed(c, g, p, seed);
    };
    // One shared optical frame. The SVG's own 24-unit margins balance its
    // silhouette; colour never fills the surrounding circular glass.
    let size = (g.size * 3 + 2) / 4;
    icons::draw(
        c,
        icon,
        g.x + (g.size - size) / 2,
        g.y + (g.size - size) / 2,
        size,
        p.light,
    );
}

fn installed(c: &mut Canvas<'_>, g: Geometry, p: Colors, seed: u32) {
    // Mirrored 5x5 constellation: package identity, not app name, determines it.
    // Force the core so even all-zero bit patterns remain visible at tiny sizes.
    for row in 0..5 {
        for col in 0..3 {
            let bit = row * 3 + col;
            if (row == 2 && col == 2) || seed & (1 << bit) != 0 {
                for x in [17 + col * 6, 41 - col * 6] {
                    g.fill(
                        c,
                        (x, 17 + row * 6, 5, 5),
                        2,
                        if (row + col) % 3 == 0 {
                            p.accent
                        } else {
                            p.light
                        },
                        255,
                    );
                    if col == 2 {
                        break;
                    }
                }
            }
        }
    }
}
