//! Shared settings geometry for local intent input, progress and exact review.
use crate::{Action, AssistantIntentControl as Control, Font, Rect, UiState};
pub struct Layout {
    pub status: Rect,
    pub question: Rect,
    pub change: Rect,
    pub input: Rect,
    pub counter: Rect,
    pub submit: Rect,
    pub cancel: Rect,
    pub progress: Rect,
    pub details: Rect,
    pub deny: Rect,
    pub allow: Rect,
    pub height: i32,
}
pub fn layout(ui: &UiState, area: Rect, origin: i32) -> Layout {
    let x = area.x + 4;
    let w = (area.w - 8).max(44);
    let status = Rect::new(x, origin, w, 48);
    let input = Rect::new(x, origin + 116, w, 128);
    let counter = Rect::new(x, origin + 250, w, 22);
    let bw = (w - 12) / 2;
    let submit = Rect::new(x + w - bw, origin + 284, bw, 48);
    let cancel = Rect::new(x, submit.y, bw, 48);
    let phase = ui
        .assistant_intent_projection()
        .map_or(gen_system::assistant::intent::Phase::Unavailable, |p| {
            p.phase
        });
    let entering = matches!(
        phase,
        gen_system::assistant::intent::Phase::Unavailable
            | gen_system::assistant::intent::Phase::Input
            | gen_system::assistant::intent::Phase::Complete
            | gen_system::assistant::intent::Phase::Failed
    );
    let reviewing = phase == gen_system::assistant::intent::Phase::Review;
    let question = Rect::new(x, origin + 60, bw, if entering { 44 } else { 0 });
    let change = Rect::new(x + w - bw, question.y, bw, question.h);
    let (input, counter, submit, cancel) = if entering {
        (input, counter, submit, cancel)
    } else {
        (
            Rect::new(x, origin + 60, w, 0),
            Rect::new(x, origin + 60, w, 0),
            Rect::new(x, origin + 60, w, 0),
            Rect::new(x, origin + 60, w, if reviewing { 0 } else { 48 }),
        )
    };
    let mut y = if entering {
        origin + 356
    } else if reviewing {
        origin + 60
    } else {
        origin + 132
    };
    let start = y;
    if let Some(p) = ui
        .assistant_intent_projection()
        .filter(|p| p.task_count > 0)
    {
        y += 32;
        for row in p.rows.iter().flatten() {
            y += crate::components::flow_text_height(row.label.as_str(), w - 32, Font::Small)
                .max(22)
                + 32;
        }
    }
    let progress = Rect::new(x, start, w, y - start);
    let details = Rect::new(
        x,
        y + 12,
        w,
        ui.assistant_intent_projection().map_or(0, |p| {
            crate::components::flow_text_height(p.answer.as_str(), w, Font::Body)
        }),
    );
    y = details.y + details.h;
    if let Some(review) = ui
        .assistant_intent_projection()
        .and_then(|p| p.review.as_ref())
    {
        y += crate::components::flow_text_height(review.label.as_str(), w, Font::Label) + 16;
    }
    let deny = Rect::new(x, y + 12, bw, 48);
    let allow = Rect::new(x + w - bw, y + 12, bw, 48);
    if ui
        .assistant_intent_projection()
        .is_some_and(|p| p.review.is_some())
    {
        y = allow.y + allow.h;
    }
    Layout {
        status,
        question,
        change,
        input,
        counter,
        submit,
        cancel,
        progress,
        details,
        deny,
        allow,
        height: y - origin + 24,
    }
}
pub fn target(ui: &UiState, control: Control, now: u64) -> Option<Rect> {
    if !ui.assistant_intent_visible() {
        return None;
    }
    let area = ui.settings_viewport(now);
    let g = layout(ui, area, area.y - ui.list_scroll_offset());
    match control {
        Control::Purpose(purpose) if ui.assistant_intent_accepts_input() => Some(
            if purpose == gen_system::assistant::intent::Purpose::Question {
                g.question
            } else {
                g.change
            },
        ),
        Control::Focus if ui.assistant_intent_accepts_input() => Some(g.input),
        Control::Submit if ui.assistant_intent_can_submit() => Some(g.submit),
        Control::Refresh if !ui.assistant_intent_pending() && !ui.assistant_intent_available() => {
            Some(g.submit)
        }
        Control::Cancel if g.cancel.h >= 44 => Some(g.cancel),
        Control::Confirm(approved)
            if !ui.assistant_intent_pending()
                && ui.assistant_intent_projection().is_some_and(|p| {
                    p.review
                        .as_ref()
                        .is_some_and(|r| !approved || r.complete && ui.assistant_intent_available())
                }) =>
        {
            Some(if approved { g.allow } else { g.deny })
        }
        _ => None,
    }
}
pub fn hit(ui: &UiState, x: i32, y: i32, now: u64) -> Option<Action> {
    [
        Control::Focus,
        Control::Purpose(gen_system::assistant::intent::Purpose::Question),
        Control::Purpose(gen_system::assistant::intent::Purpose::Change),
        Control::Submit,
        Control::Refresh,
        Control::Cancel,
        Control::Confirm(false),
        Control::Confirm(true),
    ]
    .into_iter()
    .find(|control| target(ui, *control, now).is_some_and(|r| r.contains(x, y)))
    .map(Action::AssistantIntent)
}
