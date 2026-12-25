//! The output panel (`output-panel.tsx`): a bordered box with the task's id, its icon and its time on the top border, a hint
//! on the bottom one, and the task's output inside, indented two columns and scrolled, with a scrollbar in the last column
//! when the output is taller than the window.
//!
//! Everything here is measured from the captures (`navigation`, `streaming-resize`, `split-width`, `failing-task`) and from
//! the sources of the component library, which place the titles on the border (`render-border.ts`) and the bar
//! (`ScrollBar.js`). The scrolling itself is `pane.rs`.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use super::draw::{cell_width, dim, put, put_until};
use super::pane::View;
use super::state::{Phase, State};
use crate::run::duration::format_ms;

/// The box-drawing characters of a border: its two corners and edge on the top and the bottom, and the sides.
struct Edges {
    top_left: &'static str,
    top_right: &'static str,
    bottom_left: &'static str,
    bottom_right: &'static str,
    horizontal: &'static str,
    vertical: &'static str,
}

const LIGHT: Edges = Edges {
    top_left: "\u{250c}",
    top_right: "\u{2510}",
    bottom_left: "\u{2514}",
    bottom_right: "\u{2518}",
    horizontal: "\u{2500}",
    vertical: "\u{2502}",
};

const HEAVY: Edges = Edges {
    top_left: "\u{250f}",
    top_right: "\u{2513}",
    bottom_left: "\u{2517}",
    bottom_right: "\u{251b}",
    horizontal: "\u{2501}",
    vertical: "\u{2503}",
};

/// The length Node measures a title by: UTF-16 units.
fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The first `count` units of `text`.
fn slice(text: &str, count: usize) -> String {
    let mut taken = String::new();
    let mut units = 0;

    for character in text.chars() {
        units += character.len_utf16();

        if units > count {
            break;
        }

        taken.push(character);
    }

    taken
}

/// The pieces of a border row between its corners, left to right, `(text, is_border)`: the left title between spaces, the fill,
/// and the right title between spaces; the titles are drawn plain and the fill in the border's colour (`buildBorderWithTitle`).
fn border_row(fill: &str, width: usize, title: Option<&str>, right: Option<&str>) -> Vec<(String, bool)> {
    if title.is_none() && right.is_none() {
        return vec![(fill.repeat(width), true)];
    }

    let left = title.map(|title| format!(" {title} ")).unwrap_or_default();
    let right = right.map(|title| format!(" {title} ")).unwrap_or_default();
    let (left_length, right_length) = (length(&left), length(&right));

    if left_length + right_length >= width {
        if left_length >= width {
            return vec![(format!("{}\u{2026}", slice(&left, width.saturating_sub(1))), false)];
        }

        let remaining = width - left_length;

        if remaining > 3 {
            return vec![(left, false), (slice(&right, remaining), false)];
        }

        return vec![(left, false), (fill.repeat(remaining), true)];
    }

    vec![(left, false), (fill.repeat(width - left_length - right_length), true), (right, false)]
}

/// Draws one row of a border (corners, then `border_row`) at `y`.
fn border_line(
    buffer: &mut Buffer,
    area: Rect,
    y: u16,
    corners: (&str, &str),
    fill: &str,
    titles: (Option<&str>, Option<&str>),
    style: Style,
) {
    put(buffer, area.x, y, corners.0, style);

    let mut x = area.x + 1;

    for (text, is_border) in border_row(fill, usize::from(area.width.saturating_sub(2)), titles.0, titles.1) {
        let wide = cell_width(&text);

        put_until(buffer, x, y, &text, if is_border { style } else { Style::new() }, area.x + area.width - 1);
        x += wide;
    }

    put(buffer, area.x + area.width - 1, y, corners.1, style);
}

/// A box of this size with a border of `style`, and the titles on it.
fn frame(
    buffer: &mut Buffer,
    area: Rect,
    heavy: bool,
    style: Style,
    top: Option<&str>,
    top_right: Option<&str>,
    bottom: Option<&str>,
) {
    if area.width < 2 || area.height < 2 {
        return;
    }

    let set = if heavy { &HEAVY } else { &LIGHT };
    let last = area.y + area.height - 1;

    border_line(buffer, area, area.y, (set.top_left, set.top_right), set.horizontal, (top, top_right), style);
    border_line(buffer, area, last, (set.bottom_left, set.bottom_right), set.horizontal, (bottom, None), style);

    for y in area.y + 1..last {
        put(buffer, area.x, y, set.vertical, style);
        put(buffer, area.x + area.width - 1, y, set.vertical, style);
    }
}

/// The hint on the bottom border (`deriveBottomTitle`).
fn bottom_title(state: &State, phase: Phase, focused: bool) -> Option<String> {
    let follow = if state.auto_scroll { "" } else { "  PAUSED (f resume)" };
    let running = phase == Phase::Running;
    let fullscreen_hint = state.view == View::Split;

    if focused && running && fullscreen_hint {
        return Some(format!("\u{23ce} FULLSCREEN  i INPUT  f FOLLOW{follow}"));
    }

    if focused && running {
        return Some(format!("f FOLLOW  i INPUT{follow}"));
    }

    if focused && fullscreen_hint {
        return Some(format!("<enter> full screen{follow}"));
    }

    if focused {
        return (!follow.is_empty()).then(|| follow.to_owned());
    }

    Some("<tab> or <enter> to focus".to_owned())
}

/// The icon in front of the task's id on the top border, and the colour of the border.
fn look(phase: Phase, focused: bool) -> (&'static str, Color) {
    match phase {
        Phase::Failure => ("\u{2716}", Color::Red),
        Phase::Success | Phase::Hit => ("\u{2713}", if focused { Color::Green } else { Color::DarkGray }),
        Phase::Running => ("\u{2022}", if focused { Color::Gray } else { Color::Cyan }),
        Phase::Pending => ("\u{b7}", if focused { Color::Gray } else { Color::DarkGray }),
    }
}

/// The scrollbar's glyph for each row of a window of `viewport` rows over `content` rows at `offset`: `█` for the thumb and `░`
/// for the track, the thumb measured in half rows (`ScrollBar` of the component library).
fn bar(viewport: usize, content: usize, offset: usize) -> Vec<&'static str> {
    let content = content.max(viewport);
    let halves = viewport * 2;
    let size = ((halves as f64 * (viewport as f64 / content as f64).min(1.0)).round() as usize).max(2);
    let range = content - viewport;
    let ratio = if range > 0 { (offset as f64 / range as f64).clamp(0.0, 1.0) } else { 0.0 };
    let start = (ratio * halves.saturating_sub(size) as f64).round() as usize;
    let end = start + size;

    (0..viewport)
        .map(|row| {
            let (upper, lower) = (row * 2, row * 2 + 1);

            if (upper >= start && upper < end) || (lower >= start && lower < end) {
                "\u{2588}"
            } else {
                "\u{2591}"
            }
        })
        .collect()
}

/// Draws the output panel of `state` in `area`; `focused` gives it the heavy border.
pub(super) fn draw(state: &State, area: Rect, focused: bool, buffer: &mut Buffer) {
    let Some(row) = state.output_row() else {
        empty(area, buffer);

        return;
    };

    let task = &state.rows[row];
    let (icon, colour) = look(task.phase, focused);
    let style = Style::new().fg(colour);
    let top = format!("{icon} {}", task.id);
    let duration = match task.phase {
        Phase::Pending => None,
        Phase::Running => Some(format_ms(task.elapsed_ms)),
        _ => task.duration_ms.map(format_ms),
    };
    let bottom = bottom_title(state, task.phase, focused);

    frame(buffer, area, focused, style, Some(&top), duration.as_deref(), bottom.as_deref());

    let (Some(pane), Some(shown)) = (&state.pane, &state.shown) else {
        // No output yet: a message in the middle of the box.
        if state.text(row).is_empty() && matches!(task.phase, Phase::Pending | Phase::Running) {
            let text = "Waiting for task output\u{2026}";
            let room = usize::from(area.width).saturating_sub(6);
            let x = area.x + 3 + (room.saturating_sub(usize::from(cell_width(text))) / 2) as u16;
            let y = area.y + 2 + area.height.saturating_sub(4).saturating_sub(1) / 2;

            put_until(buffer, x, y, text, dim(), area.x + area.width.saturating_sub(3));
        }

        return;
    };

    let bar_width = u16::from(pane.has_bar());
    let limit = area.x + area.width - 3 - bar_width;
    let first = area.y + 2;

    for (index, runs) in shown.rows.iter().skip(pane.offset).take(pane.viewport).enumerate() {
        let y = first + index as u16;
        let mut x = area.x + 3;

        for run in runs {
            // A run replaces the style of the cells it is drawn over, as a task's text does on a screen of its own.
            put_until(buffer, x, y, &run.text, Style::reset().patch(run.style), limit);
            x += run.width;
        }
    }

    if pane.has_bar() {
        let style = Style::new().fg(Color::DarkGray);

        for (index, glyph) in bar(pane.viewport, pane.content, pane.offset).into_iter().enumerate() {
            put(buffer, area.x + area.width - 2, first + index as u16, glyph, style);
        }
    }
}

/// The panel when there is no task to show: a light gray box with two lines in the middle.
fn empty(area: Rect, buffer: &mut Buffer) {
    let style = Style::new().fg(Color::DarkGray);

    frame(buffer, area, false, style, None, None, None);

    let room = usize::from(area.width).saturating_sub(6);
    let y = area.y + 2 + area.height.saturating_sub(4).saturating_sub(2) / 2;

    for (offset, text) in ["Select a task to view output", "Press Enter or 1/2 to pin"].into_iter().enumerate() {
        let x = area.x + 3 + (room.saturating_sub(usize::from(cell_width(text))) / 2) as u16;

        put_until(
            buffer,
            x,
            y + offset as u16,
            text,
            Style::new().add_modifier(Modifier::DIM),
            area.x + area.width.saturating_sub(3),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(row: &[(String, bool)]) -> String {
        row.iter().map(|(text, _)| text.as_str()).collect()
    }

    #[test]
    fn a_title_sits_between_spaces_on_the_border_and_the_right_one_ends_it() {
        let row = border_row("\u{2501}", 30, Some("\u{2022} core:build"), Some("1 s 2 ms"));

        assert_eq!(text(&row), " \u{2022} core:build \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501} 1 s 2 ms ");
        assert_eq!(row.iter().filter(|(_, border)| *border).count(), 1);
    }

    #[test]
    fn a_title_that_does_not_fit_is_cut_with_an_ellipsis_and_a_right_title_gives_way() {
        assert_eq!(text(&border_row("-", 10, Some("abcdefghijklmnop"), None)), " abcdefgh\u{2026}");
        assert_eq!(text(&border_row("-", 12, Some("abcdef"), Some("12345"))), " abcdef  123");
        assert_eq!(text(&border_row("-", 16, Some("abcdef"), Some("12345678"))), " abcdef  1234567");
    }

    #[test]
    fn the_hints_on_the_bottom_border_follow_the_focus_the_state_and_the_follow_switch() {
        let mut state = State::hits("t".to_owned(), &[("a:b".to_owned(), 1)], 1, std::time::Instant::now());

        state.view = View::Split;
        assert_eq!(
            bottom_title(&state, Phase::Running, true).as_deref(),
            Some("\u{23ce} FULLSCREEN  i INPUT  f FOLLOW")
        );
        assert_eq!(bottom_title(&state, Phase::Success, true).as_deref(), Some("<enter> full screen"));
        assert_eq!(bottom_title(&state, Phase::Success, false).as_deref(), Some("<tab> or <enter> to focus"));

        state.auto_scroll = false;
        assert_eq!(
            bottom_title(&state, Phase::Running, true).as_deref(),
            Some("\u{23ce} FULLSCREEN  i INPUT  f FOLLOW  PAUSED (f resume)")
        );

        state.view = View::Fullscreen;
        assert_eq!(bottom_title(&state, Phase::Success, true).as_deref(), Some("  PAUSED (f resume)"));
        state.auto_scroll = true;
        assert_eq!(bottom_title(&state, Phase::Success, true), None);
    }

    #[test]
    fn the_thumb_is_measured_in_half_rows() {
        let glyphs = bar(34, 82, 0);

        assert_eq!(glyphs.iter().filter(|glyph| **glyph == "\u{2588}").count(), 14);
        assert_eq!(glyphs[0], "\u{2588}");
        assert_eq!(glyphs[33], "\u{2591}");
        assert_eq!(bar(34, 82, 48)[33], "\u{2588}");
    }
}
