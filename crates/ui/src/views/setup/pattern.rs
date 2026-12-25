//! The trace exists only under the finger, never on an outgoing route or after
//! submission. Public point geometry is shared with native hit testing.
use super::*;
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, now: u64, live: bool) {
    let s = &ui.system;
    let nodes = if live { s.pattern.nodes() } else { &[] };
    let tr = |fr, en| s.settings.language.choose(fr, en);
    c.centered(
        g::PATTERN_CAPTION,
        tr("Reliez au moins 6 points", "Connect at least 6 dots"),
        Font::Caption,
        SECONDARY,
    );
    for pair in nodes.windows(2) {
        let (x, y) = g::pattern_node(pair[0]);
        let (tx, ty) = g::pattern_node(pair[1]);
        for dy in -1..=1 {
            c.line(x, y + dy, tx, ty + dy, MINT, 170);
        }
    }
    if let Some(&last) = nodes.last()
        && let Some((px, py)) = s.pattern.contact()
    {
        let (x, y) = g::pattern_node(last);
        let (tx, ty) = (128 + px * 112 / 1024, 336 + py * 112 / 1024);
        c.line(x, y, tx, ty, MINT, 120);
    }
    for node in 0..9 {
        let (x, y) = g::pattern_node(node);
        let chosen = nodes.contains(&node);
        if chosen {
            let pulse = if nodes.last() == Some(&node) {
                s.feedback.response(now, ui.reduced_motion) * 3 / 1024
            } else {
                0
            };
            c.circle(x, y, 22 + pulse, MINT, 24);
            c.circle(x, y, 15, MINT, 55);
        }
        c.circle(
            x,
            y,
            if chosen { 7 } else { 5 },
            if chosen { MINT } else { INK },
            if chosen { 255 } else { 180 },
        );
    }
    if !nodes.is_empty() {
        dots(c, nodes.len(), 612);
    }
}
