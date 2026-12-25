//! The frame of the live view as a pure function: a state, a size and a clock reading go in, cells come out.
//!
//! Every position and style here is measured from Node's renderer (`tests/run_tui/captures/cached-view`, the `-cached`
//! scenarios and the probes listed in `docs/run-tui-rebuild.md`), not read off its source: columns count terminal cells;
//! the list panel is a single green border (the run is done and none failed); a row is the selection mark at column 2,
//! the icon box (6 wide, `  ✓  ` bold green) at column 3, the id at column 9, then the cache label and the duration,
//! right aligned in boxes 8 and 12 wide that end 2 columns inside the border. The text filter bar is the last two rows
//! inside the panel: a gray rule and `/ <text>` with a reversed cell for the cursor. The footer is a separator row
//! (`38;5;8`) and one row of hints, a key in bold white and its label dim, with the status summary right aligned. The
//! dialogs are drawn centred on the whole screen with the half rounded up, over the list, on `#1e1e1e`: the quit
//! dialog is 50 wide and 9 tall, the help popup 52 wide and as tall as `floor(rows * 0.8)` allows, scrolled.
//!
//! What this module does not draw (the caller declines before the view starts, see [`fits`]): a title that wraps, a
//! footer that wraps, a list that scrolls, a terminal with no room for the dialogs. A resize after the start can
//! reach those; the frame then degrades (cells are clipped, never out of the buffer) and the rows that differ are the
//! ones the slice plan lists for the resize slice.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::outpanel;
use super::pane::{Focus, View};
use super::rich;
use super::state::{Phase, State};
use crate::run::duration::format_ms;

/// The smallest terminal the view draws (`MIN_VIEWPORT_WIDTH`, `MIN_VIEWPORT_HEIGHT` of the Node app).
pub(super) const MIN_COLUMNS: u16 = 40;
pub(super) const MIN_ROWS: u16 = 10;
/// The split view's panels go side by side from this many columns (below it Node stacks them: a later slice).
pub(super) const SPLIT_MIN_COLUMNS: u16 = 100;

/// The fewest rows the view starts on: the help popup then has three rows of text (at two Node's scrolling shows other
/// rows than the top ones, which is not reproduced), and the quit dialog its nine.
const MIN_LIST_ROWS: u16 = 14;
const DIALOG_WIDTH: u16 = 50;
const DIALOG_HEIGHT: u16 = 9;
const HELP_WIDTH: u16 = 52;
/// What the help popup is made of around its scrolling text: a border and a blank row on each side, the title and the blank
/// row after it, the blank row before the footer and the footer.
const HELP_FRAME: u16 = 8;
/// The room a line of the help has beside the scrollbar: the popup's width less its border, padding and the bar.
const HELP_TEXT_WIDTH: usize = HELP_WIDTH as usize - 7;
/// `STATUS_ICON_WIDTH` and `DURATION_COLUMN_WIDTH` of the task list (the cache column is 8 wide, `Local` right aligned).
const ICON_BOX: u16 = 6;
const DURATION_BOX: u16 = 12;

/// A hint: key, label, and the spaces between them.
type Hint = (&'static str, &'static str, usize);

/// The hints of a run that is still going.
const RUNNING_HINTS: [Hint; 6] = [
    ("q", "QUIT", 1),
    ("?", "HELP", 1),
    // Node measures the two arrows as four columns and puts its one-column gap after that: three spaces are drawn.
    ("\u{2191}\u{2193}", "NAV", 3),
    ("/", "FILTER", 1),
    ("F", "STATUS", 1),
    ("\u{23ce}", "OUTPUT", 1),
];

/// The hints of a finished run when the selected task did not fail.
const DONE_HINTS: [Hint; 6] = [
    ("q", "QUIT", 1),
    ("r", "RERUN", 1),
    ("?", "HELP", 1),
    ("\u{2191}\u{2193}", "NAV", 3),
    ("F", "FILTER", 1),
    ("\u{23ce}", "OUTPUT", 1),
];

/// The same with `R RETRY` after `r RERUN`: shown while the selected task failed.
const RETRY_HINTS: [Hint; 7] = [
    ("q", "QUIT", 1),
    ("r", "RERUN", 1),
    ("R", "RETRY", 1),
    ("?", "HELP", 1),
    ("\u{2191}\u{2193}", "NAV", 3),
    ("F", "FILTER", 1),
    ("\u{23ce}", "OUTPUT", 1),
];
/// The hints of the split view while the list has the focus, of its output panel, and of the fullscreen panel, as the widest
/// of each (a task that runs shows `i INPUT`).
const SPLIT_LIST_HINTS: [Hint; 7] = [
    ("q", "QUIT", 1),
    ("?", "HELP", 1),
    ("\u{2191}\u{2193}", "NAV", 3),
    ("/", "FILTER", 1),
    ("F", "STATUS", 1),
    ("\u{23ce}", "FULLSCREEN", 1),
    ("Tab", "PANEL", 1),
];
const SPLIT_OUTPUT_HINTS: [Hint; 7] = [
    ("q", "QUIT", 1),
    ("Esc", "BACK", 1),
    ("\u{2191}\u{2193}", "SCROLL", 3),
    ("i", "INPUT", 1),
    ("\u{23ce}", "FULLSCREEN", 1),
    ("Tab", "PANEL", 1),
    ("?", "HELP", 1),
];
const FULLSCREEN_HINTS: [Hint; 5] =
    [("Esc", "BACK", 1), ("\u{2191}\u{2193}", "SCROLL", 3), ("^u ^d", "PAGE", 1), ("i", "INPUT", 1), ("q", "QUIT", 1)];
/// The hints of a finished run in the split view (`FULLSCREEN` where the list view says `OUTPUT`), with and without `R RETRY`.
const DONE_SPLIT_HINTS: [Hint; 6] = [
    ("q", "QUIT", 1),
    ("r", "RERUN", 1),
    ("?", "HELP", 1),
    ("\u{2191}\u{2193}", "NAV", 3),
    ("F", "FILTER", 1),
    ("\u{23ce}", "FULLSCREEN", 1),
];
const RETRY_SPLIT_HINTS: [Hint; 7] = [
    ("q", "QUIT", 1),
    ("r", "RERUN", 1),
    ("R", "RETRY", 1),
    ("?", "HELP", 1),
    ("\u{2191}\u{2193}", "NAV", 3),
    ("F", "FILTER", 1),
    ("\u{23ce}", "FULLSCREEN", 1),
];
/// The columns between two hints.
const HINT_GAP: usize = 2;
/// The widest label the status summary can add (`[running]`) and the space before it.
const WIDEST_FILTER_LABEL: usize = "[running]".len() + 1;
/// The spinner of the running rows (`<Spinner type="dots">`), a frame every 100 ms.
pub(super) const SPINNER: [&str; 10] = [
    "\u{280b}", "\u{2819}", "\u{2839}", "\u{2838}", "\u{283c}", "\u{2834}", "\u{2826}", "\u{2827}", "\u{2807}",
    "\u{280f}",
];

/// How many terminal cells a text takes (ratatui's width: ambiguous characters count as one, as in Node's view).
pub(super) fn cell_width(text: &str) -> u16 {
    u16::try_from(Span::raw(text).width()).unwrap_or(u16::MAX)
}

pub(super) fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

fn hint_key() -> Style {
    Style::new().fg(Color::Gray).add_modifier(Modifier::BOLD)
}

/// The summary's segments, left to right, with the gap of one column between them: `✓ <succeeded>` (bold green),
/// `✓ <cached>` (dim), `✗ <failed>` (bold red), `◷ <running>` (cyan), `<total> total` (dim) and the status filter's label.
/// A count of zero is left out.
fn summary_segments(state: &State) -> Vec<(String, Style)> {
    let mut segments = Vec::new();

    if state.succeeded() > 0 {
        segments.push((
            format!("\u{2713} {}", state.succeeded()),
            Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
        ));
    }

    if state.cached() > 0 {
        segments.push((format!("\u{2713} {}", state.cached()), dim()));
    }

    if state.failed() > 0 {
        segments
            .push((format!("\u{2717} {}", state.failed()), Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)));
    }

    if state.running() > 0 {
        segments.push((format!("\u{25f7} {}", state.running()), Style::new().fg(Color::Cyan)));
    }

    segments.push((format!("{} total", state.total()), dim()));

    if let Some(label) = state.status.label() {
        segments.push((label.to_owned(), Style::new().fg(Color::Yellow)));
    }

    segments
}

/// The width of the summary: its segments and the gaps between them.
fn summary_width(segments: &[(String, Style)]) -> usize {
    segments.iter().map(|(text, _)| text.chars().count()).sum::<usize>() + segments.len() - 1
}

/// The width of the status summary of a finished, fully cached run when no status filter is on: `✓ <cached> <total> total`.
fn cached_summary_width(cached: usize, total: usize) -> usize {
    format!("\u{2713} {cached} {total} total").chars().count()
}

fn hint_width(hint: &Hint) -> usize {
    hint.0.chars().count() + hint.2 + hint.1.chars().count()
}

/// The width of the hints with the gaps between them.
fn hints_width(hints: &[Hint]) -> usize {
    hints.iter().map(hint_width).sum::<usize>() + HINT_GAP * (hints.len() - 1)
}

/// The hints the footer shows now (the order of the branches is Node's: fullscreen, a finished run, the split view's output
/// panel, the rest): `R RETRY` while the selected task failed, `i INPUT` while the task of an output panel runs.
fn hints_of(state: &State) -> Vec<Hint> {
    let running_output = state.output_row().is_some_and(|row| state.rows[row].phase == Phase::Running);
    let enter = if state.view == View::List { "OUTPUT" } else { "FULLSCREEN" };

    if state.view == View::Fullscreen {
        let mut hints: Vec<Hint> = vec![("Esc", "BACK", 1), ("\u{2191}\u{2193}", "SCROLL", 3), ("^u ^d", "PAGE", 1)];

        if running_output {
            hints.push(("i", "INPUT", 1));
        }

        hints.push(("q", "QUIT", 1));

        return hints;
    }

    if state.done {
        let selected = state.visible().get(state.selected).copied();
        let mut hints: Vec<Hint> = vec![("q", "QUIT", 1), ("r", "RERUN", 1)];

        if selected.is_some_and(|index| state.rows[index].phase == Phase::Failure) {
            hints.push(("R", "RETRY", 1));
        }

        hints.extend([("?", "HELP", 1), ("\u{2191}\u{2193}", "NAV", 3), ("F", "FILTER", 1), ("\u{23ce}", enter, 1)]);

        return hints;
    }

    if state.view == View::Split && state.focus == Focus::Output {
        let mut hints: Vec<Hint> = vec![("q", "QUIT", 1), ("Esc", "BACK", 1), ("\u{2191}\u{2193}", "SCROLL", 3)];

        if running_output {
            hints.push(("i", "INPUT", 1));
        }

        hints.extend([("\u{23ce}", "FULLSCREEN", 1), ("Tab", "PANEL", 1), ("?", "HELP", 1)]);

        return hints;
    }

    let mut hints: Vec<Hint> = vec![
        ("q", "QUIT", 1),
        ("?", "HELP", 1),
        ("\u{2191}\u{2193}", "NAV", 3),
        ("/", "FILTER", 1),
        ("F", "STATUS", 1),
        ("\u{23ce}", enter, 1),
    ];

    if state.view == View::Split {
        hints.push(("Tab", "PANEL", 1));
    }

    hints
}

/// The lines the hints are laid out on (as indices into `hints`): a flex row with a gap of 2 that wraps, in the room the
/// summary leaves (its width and one column of padding at each end, and the padding of the hints' own box).
fn hint_lines(hints: &[Hint], summary: usize, columns: u16) -> Vec<Vec<usize>> {
    let room = usize::from(columns).saturating_sub(summary + 2 + 2);
    let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
    let mut used = 0;

    for (index, hint) in hints.iter().enumerate() {
        let width = hint_width(hint);
        let line = lines.last_mut().expect("a line");

        if line.is_empty() {
            line.push(index);
            used = width;
        } else if used + HINT_GAP + width <= room {
            line.push(index);
            used += HINT_GAP + width;
        } else {
            lines.push(vec![index]);
            used = width;
        }
    }

    lines
}

/// Whether the terminal is below what Node draws a list in: it shows only a notice.
pub(super) fn is_too_small(columns: u16, rows: u16) -> bool {
    columns < MIN_COLUMNS || rows < MIN_ROWS
}

/// Whether the split view of this run fits a terminal of `columns` x `rows` the way the view draws it: side by side (from 100
/// columns), and with a room for every task's row in the compact list under a header that wraps (its worst case: the widest
/// title it will have, the slots' panel, the filter bar and the widest footer). The entry checks do not ask this: a run that
/// does not fit it is drawn all the same, and `Enter` does nothing (the stacked layout and a scrolling list are later slices).
pub(super) fn split_fits(state: &State, columns: u16, rows: u16) -> bool {
    if columns < SPLIT_MIN_COLUMNS || is_too_small(columns, rows) {
        return false;
    }

    let total = state.total();
    let digits = total.to_string().len();
    let counts = total.min(4);
    let summary = counts * (2 + digits) + format!("{total} total").len() + "[running]".len() + (counts + 1);
    let lines = [
        &SPLIT_LIST_HINTS[..],
        &SPLIT_OUTPUT_HINTS[..],
        &FULLSCREEN_HINTS[..],
        &DONE_SPLIT_HINTS[..],
        &RETRY_SPLIT_HINTS[..],
    ]
    .iter()
    .map(|hints| hint_lines(hints, summary, columns).len())
    .max()
    .unwrap_or(1);
    let slots = state.settings.slots.min(total);
    let parallel = if slots > 1 { slots + 3 } else { 0 };
    // The panel's width with the output panel showing text (shrunk) and with its message (as wanted).
    let wanted = (f32::from(columns) * 0.4).floor();
    let shrunk = wanted + (-wanted / (wanted + f32::from(columns))) * wanted;
    let header = [format!("Completed {} (xxxxxxxxxx)", state.description), format!("Running {}...", state.description)]
        .iter()
        .flat_map(|title| [wanted, shrunk].map(|panel| usize::from(compact_header(panel, title).1)))
        .max()
        .unwrap_or(1);

    // A row is the mark, the icon's box, the id and a pin label inside the panel's border and padding; the slots' panel adds the
    // `Waiting for task...` row while the run goes. Node wraps and shrinks a row that does not fit, which is not drawn.
    let with_bar = wanted
        + ((f32::from(columns) - wanted - (f32::from(columns) + 1.0)) / (wanted + f32::from(columns) + 1.0)) * wanted;
    let narrowest = wanted.min(with_bar).round() as usize;
    let longest_id = state.rows.iter().map(|row| row.id.chars().count()).max().unwrap_or(0);
    let room = narrowest.saturating_sub(3 + usize::from(ICON_BOX) + 2);
    let waiting = if parallel > 0 && !state.done { "Waiting for task...".len() } else { 0 };

    longest_id + 4 <= room
        && waiting <= room
        && total + 2 + header + 2 + parallel + 2 + 1 + footer_height(lines) <= usize::from(rows)
}

/// Whether Node draws a finished, fully cached run on one screen of `columns` x `rows` the way [`render`] does, whatever
/// the person does with the keys that the view takes: the title on one row (`columns - 30` cells are left for it), the
/// hints and the widest summary (with the status filter's label) on one row (one column of padding at each end of both),
/// every task on its own row without a scrollbar even with the filter bar open, and a row that holds the longest id with a pin
/// label after it. What no check can promise is a text in the filter bar wider than the panel. A terminal below the
/// minimum fits: the notice does not depend on the run (the caller then asks the same of a usual size, which the
/// terminal is expected to grow to).
pub(super) fn fits(state: &State, columns: u16, rows: u16) -> bool {
    if is_too_small(columns, rows) {
        return true;
    }

    let title = state.title();
    let columns = usize::from(columns);
    let longest_id = state.rows.iter().map(|row| row.id.chars().count()).max().unwrap_or(0);

    rows >= MIN_LIST_ROWS
        && title.chars().count() + 30 <= columns
        && hints_width(&DONE_HINTS) + cached_summary_width(state.cached(), state.total()) + WIDEST_FILTER_LABEL + 4
            <= columns
        && state.rows.len() + 9 <= usize::from(rows)
        // the mark, the icon box, the id and a pin label, the two columns and the panel's frame and padding
        && longest_id + 4 + 31 <= columns
        && state
            .rows
            .iter()
            .all(|row| row.duration_ms.is_none_or(|took| format_ms(took).chars().count() < usize::from(DURATION_BOX)))
}

/// What [`fits`] asks of a run that executes tasks, which cannot know its durations or its end: the title is checked with
/// a ten-character duration (the longest that keeps it on one row at 80 columns, and `Running ...` is shorter), the
/// footer may wrap its hints onto as many lines as the widest summary and the longest set of hints need (the panel then
/// loses those rows), and every task must have its own row beside the slots' panel, the filter bar and the footer in
/// the worst case.
pub(super) fn fits_run(state: &State, columns: u16, rows: u16) -> bool {
    if is_too_small(columns, rows) {
        return true;
    }

    let total = state.total();
    let digits = total.to_string().len();
    // The widest summary: every count that can show with `total` of them in all, a `total` and the longest label.
    let counts = total.min(4);
    let summary = counts * (2 + digits) + format!("{total} total").len() + "[running]".len() + (counts + 1);
    let worst_lines = [&RUNNING_HINTS[..], &DONE_HINTS[..], &RETRY_HINTS[..]]
        .iter()
        .map(|hints| hint_lines(hints, summary, columns).len())
        .max()
        .unwrap_or(1);
    let slots = state.settings.slots.min(total);
    let parallel = if slots > 1 { slots + 3 } else { 0 };
    let title = format!("Completed {} (xxxxxxxxxx)", state.description);
    let longest_id = state.rows.iter().map(|row| row.id.chars().count()).max().unwrap_or(0);

    // The panel: the borders, the header, the list with a row of padding each side, the filter bar's two rows, the
    // slots' panel; and the footer: a rule and the lines of hints.
    rows >= MIN_LIST_ROWS
        && title.chars().count() + 30 <= usize::from(columns)
        && total + 2 + 1 + 2 + parallel + 2 + 1 + footer_height(worst_lines) <= usize::from(rows)
        && longest_id + 4 + 31 <= usize::from(columns)
}

/// The width of the task list panel beside the output panel, before it is put on the cell grid: `floor(columns * 0.4)` wide,
/// and shrunk in proportion to the output panel's basis when the two together are wider than the terminal. A panel that shows
/// text has the terminal's width as its basis, and one more when it draws a scrollbar (measured: `docs/run-tui-rebuild.md`,
/// section 3.2); the waiting message and the empty panel are as wide as their text, so nothing shrinks. In the single
/// precision the layout engine computes in.
fn list_basis(state: &State, columns: u16) -> f32 {
    let wanted = (f32::from(columns) * 0.4).floor();
    let bar = state.pane.as_ref().is_some_and(|pane| pane.has_bar());
    let other = if state.panel_shows_text() { f32::from(columns) + f32::from(u8::from(bar)) } else { 36.0 };

    if wanted + other <= f32::from(columns) {
        wanted
    } else {
        wanted + ((f32::from(columns) - wanted - other) / (wanted + other)) * wanted
    }
}

/// The width of the task list panel beside the output panel, in cells.
pub(super) fn list_width(state: &State, columns: u16) -> u16 {
    (list_basis(state, columns).round() as u16).min(columns)
}

/// The rows from the top of the screen to the row of the panels' lower border, and the lines the hints are on.
fn body(state: &State, columns: u16, rows: u16) -> (u16, Vec<Vec<usize>>) {
    let segments = summary_segments(state);
    let lines = hint_lines(&hints_of(state), summary_width(&segments), columns);

    (rows.saturating_sub(2 + footer_height(lines.len()) as u16), lines)
}

/// The size of the output panel's box on a terminal of this size, when the view shows one: what the scroll view measures.
pub(super) fn output_size(state: &State, columns: u16, rows: u16) -> Option<(u16, u16)> {
    if is_too_small(columns, rows) {
        return None;
    }

    let (bottom, _) = body(state, columns, rows);

    match state.view {
        View::List => None,
        View::Split => Some((columns.saturating_sub(list_width(state, columns)), bottom + 1)),
        View::Fullscreen => Some((columns, bottom + 1)),
    }
}

/// Draws `state` over the whole of `area` (a buffer as large as the terminal). `seconds` is what the quit dialog shows
/// while it is open.
pub(super) fn render(state: &State, seconds: Option<u64>, area: Rect, buffer: &mut Buffer) {
    if is_too_small(area.width, area.height) {
        too_small(area, buffer);

        return;
    }

    let (columns, rows) = (area.width, area.height);
    let segments = summary_segments(state);
    let hints = hints_of(state);
    let lines = hint_lines(&hints, summary_width(&segments), columns);

    // The footer is a rule and the lines of hints (a wrapped line is two blank rows below the one before it: the flex row's
    // gap is for both axes); the panels take the rest.
    let bottom = rows.saturating_sub(2 + footer_height(lines.len()) as u16);

    match state.view {
        View::List => panel(
            state,
            Frame { width: columns, basis: f32::from(columns), bottom, compact: false, focused: true },
            buffer,
        ),
        View::Split => {
            let list = list_width(state, columns);

            panel(
                state,
                Frame {
                    width: list,
                    basis: list_basis(state, columns),
                    bottom,
                    compact: true,
                    focused: state.focus == Focus::Tasks,
                },
                buffer,
            );
            outpanel::draw(state, Rect::new(list, 0, columns - list, bottom + 1), state.focus == Focus::Output, buffer);
        }
        View::Fullscreen => outpanel::draw(state, Rect::new(0, 0, columns, bottom + 1), true, buffer),
    }

    footer(&segments, &hints, &lines, columns, rows, buffer);

    // Node builds the quit dialog before the help popup and paints in that order, so when both are open the popup is on top.
    if let Some(seconds) = seconds {
        quit_dialog(seconds, columns, rows, buffer);
    }

    if let Some(offset) = state.help {
        help(offset, columns, rows, buffer);
    }
}

/// Writes `text` at a cell; what lies outside the buffer is clipped.
pub(super) fn put(buffer: &mut Buffer, x: u16, y: u16, text: &str, style: Style) {
    if x < buffer.area.width && y < buffer.area.height {
        buffer.set_string(x, y, text, style);
    }
}

/// Writes `text` at a cell, up to the column `limit` (exclusive).
pub(super) fn put_until(buffer: &mut Buffer, x: u16, y: u16, text: &str, style: Style, limit: u16) {
    let limit = limit.min(buffer.area.width);

    if x < limit && y < buffer.area.height {
        buffer.set_stringn(x, y, text, usize::from(limit - x), style);
    }
}

/// What `panel` draws into: the panel's width (the terminal's in the list view, narrower beside the output panel), the width the
/// layout engine gave it before the cell grid (the compact header's layout depends on it), the row of its lower border, whether it is the compact list of the
/// split view (no cache and duration columns, a header that wraps) and whether it has the focus.
#[derive(Clone, Copy)]
struct Frame {
    width: u16,
    basis: f32,
    bottom: u16,
    compact: bool,
    focused: bool,
}

/// The colour of the task list panel's border: red when the run is over and a task failed, green when it is over and
/// none did, white while it goes and the panel has the focus, gray when it has not.
fn border_colour(state: &State, focused: bool) -> Color {
    match (state.done, state.failed() > 0) {
        (true, true) => Color::Red,
        (true, false) => Color::Green,
        (false, _) if focused => Color::Gray,
        (false, _) => Color::DarkGray,
    }
}

/// One task's row (the selection mark, the icon in its box, the id and its pin label, the cache label and the
/// duration), also the form of a running task in the slots' panel.
fn task_row(state: &State, index: usize, selected: bool, y: u16, frame: Frame, buffer: &mut Buffer) {
    let columns = frame.width;
    let row = &state.rows[index];
    let icon = match row.phase {
        Phase::Pending => ("  \u{b7}  ", Style::new().fg(Color::Indexed(8)).add_modifier(Modifier::BOLD)),
        Phase::Running => ("", Style::new().fg(Color::Gray).add_modifier(Modifier::BOLD)),
        Phase::Success | Phase::Hit => ("  \u{2713}  ", Style::new().fg(Color::Green).add_modifier(Modifier::BOLD)),
        Phase::Failure => ("  \u{2716}  ", Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)),
    };

    // Only the panel that has the focus marks its selection.
    let selected = selected && frame.focused;

    put(buffer, 2, y, if selected { ">" } else { " " }, Style::new());

    if row.phase == Phase::Running {
        put(buffer, 3, y, &format!("  {}  ", SPINNER[state.frame % SPINNER.len()]), icon.1);
    } else {
        put(buffer, 3, y, icon.0, icon.1);
    }

    // The compact list is as wide as the room beside the output panel; `split_fits` keeps it from being narrower than a row.
    let limit = if frame.compact { columns.saturating_sub(2) } else { buffer.area.width };

    put_until(
        buffer,
        3 + ICON_BOX,
        y,
        &row.id,
        if selected { Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED) } else { Style::new() },
        limit,
    );

    // `[1]` for the task in the first slot, else `[2]`.
    let pin = if state.pins[0] == Some(index) {
        Some(" [1]")
    } else if state.pins[1] == Some(index) {
        Some(" [2]")
    } else {
        None
    };

    if let Some(label) = pin {
        put_until(buffer, 3 + ICON_BOX + cell_width(&row.id), y, label, dim(), limit);
    }

    if frame.compact {
        return;
    }

    // The boxes end 2 columns inside the border: 1 of border and 1 of padding.
    let duration_end = columns - 2;
    let cache_end = duration_end - DURATION_BOX;
    let (cache, cache_style) = match row.phase {
        Phase::Pending | Phase::Running => ("\u{2026}", dim()),
        Phase::Hit => ("Local", Style::new()),
        Phase::Success | Phase::Failure => ("\u{2014}", dim()),
    };
    let (duration, duration_style) = match row.phase {
        Phase::Pending => ("\u{2026}".to_owned(), dim()),
        Phase::Running => (format_ms(row.elapsed_ms), Style::new()),
        _ => (row.duration_ms.map_or_else(|| "\u{2014}".to_owned(), format_ms), Style::new()),
    };

    // Node lays the em dash out as two columns wide (and draws it in one), so a right-aligned dash sits one column left of
    // where a one-column text would end.
    let laid_out = |text: &str| if text == "\u{2014}" { 2 } else { cell_width(text) };

    put(buffer, cache_end - laid_out(cache), y, cache, cache_style);
    put(buffer, duration_end - laid_out(&duration), y, &duration, duration_style);
}

/// What the layout engine does with a coordinate on the pixel grid: a value within a ten-thousandth of a whole number is that
/// number, a text box's left edge goes down, and its right edge up when the box has a fractional width and down when it has not.
fn grid(value: f32, ceil: bool, floor: bool) -> f32 {
    let fraction = value % 1.0;

    if fraction.abs() < 0.0001 {
        value - fraction
    } else if (fraction - 1.0).abs() < 0.0001 {
        value - fraction + 1.0
    } else if ceil {
        value.ceil()
    } else if floor {
        value.floor()
    } else {
        value.round()
    }
}

/// A text's width in cells and how many rows it takes in a box `available` cells wide (`measureTextNode`): the text as it is
/// when it fits, else its wrap at the whole cells that are there.
fn measure(text: &str, available: f32) -> (f32, usize) {
    let natural = f32::from(cell_width(text));

    if natural <= available {
        return (natural, 1);
    }

    let rows = rich::wrap_plain(text, available.floor().max(0.0) as usize);

    (rows.iter().map(|row| f32::from(cell_width(row))).fold(0.0, f32::max), rows.len())
}

/// The header of the compact task list: the ` VIS ` badge and the title (with the space before it) in a row of two text boxes
/// that share the panel's width. Both shrink in proportion to what they measure when they do not fit, the boxes are put on
/// the cell grid (so a badge can lose its last column to the title's first, and a title box can reach into the padding), and
/// each text wraps in its box. Returns the rows to draw, as `(column, row, text)` with the badge first, and the height.
pub(super) fn compact_header(panel: f32, title: &str) -> (Vec<(u16, u16, String, bool)>, u16) {
    let room = panel - 4.0;
    let badge = " VIS ";
    let text = format!(" {title}");
    let (badge_basis, _) = measure(badge, room);
    let (text_basis, _) = measure(&text, room);
    let (mut badge_size, mut text_size) = (badge_basis, text_basis);
    let total = badge_size + text_size;

    if total > room {
        let share = (room - total) / total;

        badge_size = badge_basis + share * badge_basis;
        text_size = text_basis + share * text_basis;
    }

    let badge_right = 1.0 + badge_size;
    let text_right = badge_right + text_size;
    let place = |left: f32, right: f32, size: f32| {
        let fractional = (size % 1.0).abs() >= 0.0001 && ((size % 1.0) - 1.0).abs() >= 0.0001;

        (grid(left, false, true) as u16, grid(right, fractional, !fractional) as u16)
    };
    let (badge_left, badge_end) = place(1.0, badge_right, badge_size);
    let (text_left, text_end) = place(badge_right, text_right, text_size);
    let height = measure(badge, badge_size).1.max(measure(&text, text_size).1) as u16;
    let mut items = Vec::new();

    for (row, line) in
        rich::wrap_plain(badge, usize::from(badge_end.saturating_sub(badge_left))).into_iter().enumerate()
    {
        items.push((badge_left, row as u16, line, true));
    }

    for (row, line) in rich::wrap_plain(&text, usize::from(text_end.saturating_sub(text_left))).into_iter().enumerate()
    {
        items.push((text_left, row as u16, line, false));
    }

    (items, height)
}

/// The task list panel: border, header row, blank row, one row per task, the panel of the running slots, and the filter
/// bar. `frame.bottom` is the row of the lower border.
fn panel(state: &State, frame: Frame, buffer: &mut Buffer) {
    let Frame { width, basis, bottom, compact, focused } = frame;
    let border = Style::new().fg(border_colour(state, focused));

    put(buffer, 0, 0, &format!("\u{250c}{}\u{2510}", "\u{2500}".repeat(usize::from(width) - 2)), border);
    put(buffer, 0, bottom, &format!("\u{2514}{}\u{2518}", "\u{2500}".repeat(usize::from(width) - 2)), border);

    for y in 1..bottom {
        put(buffer, 0, y, "\u{2502}", border);
        put(buffer, width - 1, y, "\u{2502}", border);
    }

    // The header: the badge, the title, and the two column titles (the compact list has the title only, and it wraps).
    let mut header = 1;

    if compact {
        let (items, height) = compact_header(basis, &state.title());
        let badge = Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED);

        for (x, row, text, is_badge) in items {
            // The title is drawn over the badge's last column when their boxes overlap: it replaces the cell's style, not patches it.
            put_until(buffer, 1 + x, 1 + row, &text, if is_badge { badge } else { Style::reset() }, width - 1);
        }

        header = height.max(1);
    } else {
        put(buffer, 2, 1, " VIS ", Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED));
        put(buffer, 7, 1, &format!(" {}", state.title()), Style::new());
        put(buffer, width - 19, 1, "Cache", dim());
        put(buffer, width - 10, 1, "Duration", dim());
    }

    // The filter bar takes the last two rows inside the panel: a rule, and the prompt with the text and a cursor.
    let list_end = if state.filter_active { bottom.saturating_sub(2) } else { bottom };

    if state.filter_active {
        put(
            buffer,
            1,
            bottom.saturating_sub(2),
            &"\u{2500}".repeat(usize::from(width) - 2),
            Style::new().fg(Color::Indexed(8)),
        );
        put(buffer, 2, bottom.saturating_sub(1), "/ ", Style::new().fg(Color::Gray).add_modifier(Modifier::BOLD));
        // What is drawn is the text without its control characters (they take no cell).
        let shown: String = state.filter_text.chars().filter(|character| !character.is_control()).collect();

        put_until(buffer, 4, bottom.saturating_sub(1), &shown, Style::new(), width - 2);

        let cursor = 4_u16.saturating_add(cell_width(&shown));

        put_until(
            buffer,
            cursor,
            bottom.saturating_sub(1),
            " ",
            Style::new().add_modifier(Modifier::REVERSED),
            width - 2,
        );
    }

    let visible = state.visible();
    let selected = visible.get(state.selected).copied();

    // The slots' panel (the rows that are running, and a `Waiting for task...` for a slot nothing fills) when there is
    // more than one slot's worth of work: a rule, a blank row, a row per slot, a blank row.
    let running: Vec<usize> =
        visible.iter().copied().filter(|&index| state.rows[index].phase == Phase::Running).collect();
    let pending = visible.iter().filter(|&&index| state.rows[index].phase == Phase::Pending).count();
    let slots = state.settings.slots.min(running.len() + pending);
    let parallel = if slots > 1 { slots as u16 + 3 } else { 0 };
    let list_end = list_end.saturating_sub(parallel);

    if parallel > 0 {
        let top = list_end;

        put(buffer, 1, top, &"\u{2500}".repeat(usize::from(width) - 2), Style::new().fg(Color::Indexed(8)));

        for slot in 0..slots {
            let y = top + 2 + slot as u16;

            match running.get(slot) {
                Some(&index) => task_row(state, index, Some(index) == selected, y, frame, buffer),
                None => {
                    put(buffer, 2, y, " ", Style::new());
                    put(buffer, 3, y, "  \u{b7}  ", Style::new().fg(Color::Indexed(8)).add_modifier(Modifier::BOLD));
                    put(buffer, 3 + ICON_BOX, y, "Waiting for task...", dim());
                }
            }
        }
    }

    // The rows start under the header and its blank row (a header that wraps pushes them down).
    for (position, &index) in visible.iter().enumerate() {
        let y = 2 + header + position as u16;

        if y >= list_end {
            break;
        }

        task_row(state, index, Some(index) == selected, y, frame, buffer);
    }
}

/// The rows the lines of hints take: a row each, and two rows of gap between one line and the next.
fn footer_height(lines: usize) -> usize {
    lines + 2 * lines.saturating_sub(1)
}

/// The separator, the lines of hints and the status summary (on the first line).
fn footer(
    segments: &[(String, Style)],
    hints: &[Hint],
    lines: &[Vec<usize>],
    columns: u16,
    rows: u16,
    buffer: &mut Buffer,
) {
    let first = rows.saturating_sub(footer_height(lines.len()) as u16);

    put(
        buffer,
        0,
        first.saturating_sub(1),
        &"\u{2500}".repeat(usize::from(columns)),
        Style::new().fg(Color::Indexed(8)),
    );

    for (line, members) in lines.iter().enumerate() {
        let y = first + 3 * line as u16;
        let mut x = 1_u16;

        for (position, &index) in members.iter().enumerate() {
            let (key, label, gap) = hints[index];

            if position > 0 {
                x += HINT_GAP as u16;
            }

            put(buffer, x, y, key, hint_key());
            x += key.chars().count() as u16 + gap as u16;
            put(buffer, x, y, label, dim());
            x += label.chars().count() as u16;
        }
    }

    // The segments, one space apart, ending one column inside the right edge.
    let width = summary_width(segments);
    let mut x = columns.saturating_sub(1 + width as u16);

    for (text, style) in segments {
        put(buffer, x, first, text, *style);
        x += text.chars().count() as u16 + 1;
    }
}

/// The dialog's frame: `#1e1e1e` behind everything, and a cyan rounded border.
fn dialog_frame(buffer: &mut Buffer, left: u16, top: u16, width: u16, height: u16) -> Style {
    let background = Color::Rgb(30, 30, 30);
    let base = Style::new().bg(background);
    let border = base.fg(Color::Cyan);

    for y in top..top + height {
        for x in left..left + width {
            if x < buffer.area.width && y < buffer.area.height {
                let cell = &mut buffer[(x, y)];

                cell.reset();
                cell.set_symbol(" ");
                cell.set_style(base);
            }
        }
    }

    if width < 2 || height < 2 {
        return base;
    }

    let inner = usize::from(width) - 2;

    put(buffer, left, top, &format!("\u{256d}{}\u{256e}", "\u{2500}".repeat(inner)), border);
    put(buffer, left, top + height - 1, &format!("\u{2570}{}\u{256f}", "\u{2500}".repeat(inner)), border);

    for y in top + 1..top + height - 1 {
        put(buffer, left, y, "\u{2502}", border);
        put(buffer, left + width - 1, y, "\u{2502}", border);
    }

    base
}

/// The quit dialog: `Exiting in N…`, a line of text and the hint to quit or stay.
fn quit_dialog(seconds: u64, columns: u16, rows: u16, buffer: &mut Buffer) {
    let width = DIALOG_WIDTH.min(columns);
    let height = DIALOG_HEIGHT.min(rows);
    // The half is rounded up: 80x24 puts the top at row 8 and the left at column 15; 81x25 at 8 and 16.
    let left = (columns - width).div_ceil(2);
    let top = (rows - height).div_ceil(2);
    let base = dialog_frame(buffer, left, top, width, height);
    let limit = left + width.saturating_sub(1);

    // Content starts two columns inside the border, below a blank row.
    let text_x = left + 3;

    put_until(
        buffer,
        text_x,
        top + 2,
        &format!("Exiting in {seconds}\u{2026}"),
        base.fg(Color::Cyan).add_modifier(Modifier::BOLD),
        limit,
    );
    put_until(
        buffer,
        text_x,
        top + 4,
        "Stay to explore the results interactively.",
        base.add_modifier(Modifier::DIM),
        limit,
    );

    // The footer is centred in the inner width; the keys are bold white inside dim text, and the text between them is
    // bold as well (as captured).
    let pieces: [(&str, Style); 5] = [
        ("Press ", base.add_modifier(Modifier::DIM)),
        ("q", base.fg(Color::Gray).add_modifier(Modifier::BOLD | Modifier::DIM)),
        (" to exit, ", base.add_modifier(Modifier::BOLD | Modifier::DIM)),
        ("any key", base.fg(Color::Gray).add_modifier(Modifier::BOLD | Modifier::DIM)),
        (" to stay", base.add_modifier(Modifier::BOLD | Modifier::DIM)),
    ];
    let inner = usize::from(width).saturating_sub(2);
    let text_width: usize = pieces.iter().map(|(text, _)| text.chars().count()).sum();
    let mut x = left + 1 + (inner.saturating_sub(text_width) / 2) as u16;

    for (text, style) in pieces {
        put_until(buffer, x, top + 6, text, style, limit);
        x += text.chars().count() as u16;
    }
}

// ------------------------------------------------------------------------------------------------------ the help

/// How a piece of the help text looks.
#[derive(Clone, Copy)]
enum Look {
    Plain,
    /// A key: bold white.
    Key,
    /// What a key does, and the rule before a heading: dim.
    Label,
    /// A heading: bold white.
    Heading,
}

type Line = Vec<(&'static str, Look)>;

/// A heading line and the blank one under it.
fn heading(name: &'static str, note: Option<&'static str>) -> [Line; 2] {
    let mut line = vec![("\u{2500}\u{2500} ", Look::Label), (name, Look::Heading)];

    if let Some(note) = note {
        line.push((note, Look::Label));
    }

    [line, Vec::new()]
}

/// The width of the first cell of a line of shortcuts, and so where the second starts, when both fit.
const CELL: usize = 24;

/// A run of spaces as a plain piece.
fn blank(count: usize) -> (&'static str, Look) {
    const SPACES: &str = "                                                  ";

    (&SPACES[..count.min(SPACES.len())], Look::Plain)
}

/// One line of the shortcuts: two (key, label) cells in a row of `width` columns. The first is a box 24 wide and the second
/// is the text after it; a second that does not fit makes both give way in proportion to their widths (`flexShrink`), and
/// what is left of the second wraps at spaces, under its own start.
fn cells(first: &[(&'static str, Look)], second: &[(&'static str, Look)], width: usize) -> Vec<Line> {
    let first_width: usize = first.iter().map(|(text, _)| text.chars().count()).sum();
    let mut line: Line = first.to_vec();

    if second.is_empty() {
        return vec![line];
    }

    let second_width: usize = second.iter().map(|(text, _)| text.chars().count()).sum();
    let start = if CELL + second_width > width {
        let overflow = (CELL + second_width - width) as f64;

        (CELL as f64 - overflow * CELL as f64 / (CELL + second_width) as f64).floor() as usize
    } else {
        CELL
    };

    line.push(blank(start.saturating_sub(first_width)));

    // The second cell by character, wrapped where a word would end past the room it has.
    let room = width.saturating_sub(start);
    let characters: Vec<(char, Look)> =
        second.iter().flat_map(|(text, look)| text.chars().map(move |character| (character, *look))).collect();
    let mut lines = Vec::new();
    let mut from = 0;

    while from < characters.len() {
        let mut end = characters.len().min(from + room);

        if end < characters.len() {
            // Break after the last space that fits (and keep it on this line); a word longer than the room is cut.
            if let Some(space) =
                characters[from..end].iter().rposition(|(character, _)| *character == ' ').filter(|&at| at > 0)
            {
                end = from + space + 1;
            }
        }

        let mut pieces: Line = if from == 0 { std::mem::take(&mut line) } else { vec![blank(start)] };

        // Runs of one look, as `&'static str` slices of the cells' texts.
        let mut position = 0;

        for (text, look) in second {
            let length = text.chars().count();
            let (low, high) = (from.max(position), end.min(position + length));

            if low < high {
                let byte =
                    |offset: usize| text.char_indices().nth(offset - position).map_or(text.len(), |(index, _)| index);

                pieces.push((&text[byte(low)..byte(high)], *look));
            }

            position += length;
        }

        lines.push(pieces);
        from = end;
    }

    lines
}

/// The text of the help popup, `vis-task-runner-app.tsx` line by line, for rows of `width` columns (30 lines at the
/// widths the popup has).
fn help_lines(width: usize) -> Vec<Line> {
    use Look::{Key, Label};

    let mut lines: Vec<Line> = Vec::new();

    lines.extend(heading("NAVIGATION", None));
    lines.extend(cells(
        &[(" \u{2191}/k", Key), (" Move up", Label)],
        &[(" \u{2193}/j", Key), (" Move down", Label)],
        width,
    ));
    lines.extend(cells(&[(" Tab", Key), (" Switch panel (split)", Label)], &[], width));
    lines.extend(cells(&[(" Esc", Key), (" Back / close", Label)], &[], width));
    lines.extend(cells(&[(" Enter", Key), (" Show output / fullscreen", Label)], &[], width));
    lines.push(Vec::new());

    lines.extend(heading("VIEWS", None));
    lines.extend(cells(&[(" Enter", Key), (" List \u{2192} Split \u{2192} Fullscreen", Label)], &[], width));
    lines.extend(cells(&[(" Esc", Key), (" Fullscreen \u{2192} Split \u{2192} List", Label)], &[], width));
    lines.push(Vec::new());

    lines.extend(heading("ACTIONS", None));
    lines.extend(cells(
        &[(" /", Key), (" Filter by text", Label)],
        &[(" F", Key), (" Filter by status", Label)],
        width,
    ));
    lines.extend(cells(
        &[(" 1", Key), ("/", Label), ("2", Key), (" Pin to output pane", Label)],
        &[(" 0", Key), (" Clear pins", Label)],
        width,
    ));
    lines.extend(cells(
        &[(" r", Key), (" Rerun all (done)", Label)],
        &[(" R", Key), (" Retry failed task", Label)],
        width,
    ));
    lines.extend(cells(&[(" i", Key), (" Interactive input (running task)", Label)], &[], width));
    lines.push(Vec::new());

    lines.extend(heading("SCROLLING", Some(" (output panel)")));
    lines.extend(cells(
        &[(" \u{2191}/k", Key), (" Scroll up", Label)],
        &[(" \u{2193}/j", Key), (" Scroll down", Label)],
        width,
    ));
    lines.extend(cells(&[(" ^u", Key), (" Page up", Label)], &[(" ^d", Key), (" Page down", Label)], width));
    lines.extend(cells(
        &[(" Home", Key), (" Top", Label)],
        &[(" End", Key), (" Bottom (resume follow)", Label)],
        width,
    ));
    lines.extend(cells(&[(" f", Key), (" Toggle auto-scroll (tail mode)", Label)], &[], width));
    lines.push(Vec::new());

    lines.extend(heading("GENERAL", None));
    lines.extend(cells(&[(" q", Key), (" Quit", Label)], &[(" ?", Key), (" Toggle help", Label)], width));

    lines
}

/// Where the help popup is and how much of its text it shows.
pub(super) struct HelpBox {
    pub(super) left: u16,
    pub(super) top: u16,
    pub(super) width: u16,
    pub(super) height: u16,
    /// Rows of text the popup shows at once.
    pub(super) viewport: usize,
    /// Rows of text there are.
    pub(super) content: usize,
}

impl HelpBox {
    /// Whether the text is taller than the window, so there is a scrollbar.
    fn scrolls(&self) -> bool {
        self.viewport > 0 && self.content > self.viewport
    }

    /// How far the text scrolls (`getBottomOffset`).
    pub(super) fn max_scroll(&self) -> usize {
        self.content.saturating_sub(self.viewport)
    }
}

/// The help popup of a terminal of this size: `min(52, columns - 4)` wide, as tall as its text and the frame make it and no
/// taller than `floor(rows * 0.8)`, centred with the half rounded up.
pub(super) fn help_box(columns: u16, rows: u16) -> HelpBox {
    let content = help_lines(HELP_TEXT_WIDTH).len();
    let width = HELP_WIDTH.min(columns.saturating_sub(4));
    let natural = content as u16 + HELP_FRAME;
    let height = natural.min((u32::from(rows) * 4 / 5) as u16);

    HelpBox {
        left: (columns - width).div_ceil(2),
        top: (rows - height.min(rows)).div_ceil(2),
        width,
        height,
        viewport: usize::from(height.saturating_sub(HELP_FRAME)),
        content,
    }
}

/// The scrollbar of a `ScrollView` of `viewport` rows over `content` rows, at `offset`: one cell per row, `█` for the
/// thumb and `░` for the track. The thumb is measured in half rows (`ScrollBar` of the component library).
fn scrollbar(viewport: usize, content: usize, offset: usize) -> Vec<&'static str> {
    let content = content.max(viewport);
    let halves = viewport * 2;
    let size = (((halves as f64) * (viewport as f64 / content as f64).min(1.0)).round() as usize).max(2);
    let range = content - viewport;
    let ratio = if range > 0 { (offset as f64 / range as f64).clamp(0.0, 1.0) } else { 0.0 };
    let start = (ratio * (halves.saturating_sub(size)) as f64).round() as usize;
    let end = start + size;

    (0..viewport)
        .map(|row| {
            let (top, bottom) = (row * 2, row * 2 + 1);
            let covered = (top >= start && top < end) || (bottom >= start && bottom < end);

            if covered {
                "\u{2588}"
            } else {
                "\u{2591}"
            }
        })
        .collect()
}

/// The help popup: `KEYBOARD SHORTCUTS`, the shortcuts (scrolled by `offset`) and how to scroll and close.
fn help(offset: usize, columns: u16, rows: u16, buffer: &mut Buffer) {
    let popup = help_box(columns, rows);
    let base = dialog_frame(buffer, popup.left, popup.top, popup.width, popup.height);
    let limit = popup.left + popup.width.saturating_sub(1);
    let text_x = popup.left + 3;

    put_until(
        buffer,
        text_x,
        popup.top + 2,
        "KEYBOARD SHORTCUTS",
        base.fg(Color::Cyan).add_modifier(Modifier::BOLD),
        limit,
    );

    let scrolls = popup.scrolls();
    let text_limit = if scrolls { popup.left + popup.width - 2 } else { limit };
    let offset = offset.min(popup.max_scroll());
    let lines = help_lines(usize::from(popup.width) - if scrolls { 7 } else { 6 });

    for row in 0..popup.viewport {
        let Some(line) = lines.get(offset + row) else { break };
        let y = popup.top + 4 + row as u16;
        let mut x = text_x;

        for (text, look) in line {
            let style = match look {
                Look::Plain => base,
                Look::Key | Look::Heading => base.fg(Color::Gray).add_modifier(Modifier::BOLD),
                Look::Label => base.add_modifier(Modifier::DIM),
            };

            put_until(buffer, x, y, text, style, text_limit);
            x += text.chars().count() as u16;
        }
    }

    if scrolls {
        let style = base.fg(Color::Cyan);

        for (row, glyph) in scrollbar(popup.viewport, popup.content, offset).into_iter().enumerate() {
            put(buffer, popup.left + popup.width - 2, popup.top + 4 + row as u16, glyph, style);
        }
    }

    // The footer, centred in the inner width less the padding. Node measures the two arrows as four columns, so the text
    // is placed as if it were 23 wide and drawn 21.
    let footer: [(&str, Style); 6] = [
        ("\u{2191}\u{2193}", base.fg(Color::Gray).add_modifier(Modifier::BOLD | Modifier::DIM)),
        (" scroll ", base.add_modifier(Modifier::BOLD | Modifier::DIM)),
        ("?", base.fg(Color::Gray).add_modifier(Modifier::BOLD | Modifier::DIM)),
        ("/", base.add_modifier(Modifier::BOLD | Modifier::DIM)),
        ("Esc", base.fg(Color::Gray).add_modifier(Modifier::BOLD | Modifier::DIM)),
        (" close", base.add_modifier(Modifier::BOLD | Modifier::DIM)),
    ];
    let measured = 23;
    let content_width = usize::from(popup.width).saturating_sub(6);
    let mut x = popup.left + 3 + (content_width.saturating_sub(measured) / 2) as u16;
    let y = popup.top + popup.height.saturating_sub(3);

    for (text, style) in footer {
        put_until(buffer, x, y, text, style, limit);
        x += text.chars().count() as u16;
    }
}

/// The notice's lines: the text word wrapped at the width of the terminal, the space after a word staying with it (so a
/// wrapped line ends in a space, which counts in the box's width) and a word longer than the terminal cut.
fn notice_lines(text: &str, columns: usize) -> Vec<String> {
    if columns == 0 {
        return Vec::new();
    }

    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut words = text.split(' ').peekable();

    while let Some(word) = words.next() {
        let mut word = word.to_owned();

        loop {
            let used = line.chars().count();

            if used > 0 && used + word.chars().count() > columns {
                lines.push(std::mem::take(&mut line));

                continue;
            }

            if word.chars().count() > columns {
                let rest = word.split_off(word.char_indices().nth(columns).map_or(word.len(), |(index, _)| index));

                lines.push(word);
                word = rest;

                continue;
            }

            break;
        }

        line.push_str(&word);

        if words.peek().is_some() {
            line.push(' ');
        }
    }

    lines.push(line);
    lines
}

/// `Terminal too small (WxH). Minimum: 40x10` in yellow, centred (Node's message: one text, wrapped at the width of the
/// terminal, left aligned in a box as wide as its longest line, which is centred with the half rounded down).
fn too_small(area: Rect, buffer: &mut Buffer) {
    let text = format!("Terminal too small ({}x{}). Minimum: {MIN_COLUMNS}x{MIN_ROWS}", area.width, area.height);
    let lines = notice_lines(&text, usize::from(area.width));
    let width = lines.iter().map(|line| line.chars().count()).max().unwrap_or(0) as u16;
    let style = Style::new().fg(Color::Yellow);
    let left = area.width.saturating_sub(width) / 2;
    let top = area.height.saturating_sub(lines.len() as u16) / 2;

    for (row, line) in lines.iter().enumerate() {
        put(buffer, left, top + row as u16, line, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `42 s 821 ms` as milliseconds.
    fn milliseconds(text: &str) -> u64 {
        let mut words = text.split(' ');
        let mut total = 0;

        while let (Some(count), Some(unit)) = (words.next(), words.next()) {
            let count: u64 = count.parse().expect("a count");

            total += count
                * match unit {
                    "ms" => 1,
                    "s" => 1000,
                    "m" => 60_000,
                    other => panic!("unit {other}"),
                };
        }

        total
    }

    fn state(title_duration: &str) -> State {
        State::hits(
            "target build for 4 projects".to_owned(),
            &[
                ("app:build".to_owned(), 41),
                ("core:build".to_owned(), 78),
                ("docs:build".to_owned(), 83),
                ("utils:build".to_owned(), 239),
            ],
            milliseconds(title_duration),
            std::time::Instant::now(),
        )
    }

    fn draw(state: &State, seconds: Option<u64>, columns: u16, rows: u16) -> Buffer {
        let area = Rect::new(0, 0, columns, rows);
        let mut buffer = Buffer::empty(area);

        render(state, seconds, area, &mut buffer);

        buffer
    }

    fn row_text(buffer: &Buffer, y: u16) -> String {
        (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>().trim_end().to_owned()
    }

    /// The cells `from` to `to` (exclusive) of a row.
    fn cells_of(buffer: &Buffer, y: u16, from: u16, to: u16) -> String {
        (from..to).map(|x| buffer[(x, y)].symbol()).collect()
    }

    /// A row of `width` cells with each text at its column and blanks between.
    fn row_of(width: usize, parts: &[(usize, &str)]) -> String {
        let mut row: Vec<char> = vec![' '; width];

        for (column, text) in parts {
            for (offset, character) in text.chars().enumerate() {
                row[column + offset] = character;
            }
        }

        row.into_iter().collect::<String>().trim_end().to_owned()
    }

    #[test]
    fn the_finished_list_is_laid_out_as_node_lays_it_out_at_80_by_24() {
        let buffer = draw(&state("217 ms"), None, 80, 24);
        let rule = "\u{2500}".repeat(78);

        assert_eq!(row_text(&buffer, 0), format!("\u{250c}{rule}\u{2510}"));
        assert_eq!(
            row_text(&buffer, 1),
            row_of(
                80,
                &[
                    (0, "\u{2502}"),
                    (2, " VIS "),
                    (7, " Completed target build for 4 projects (217 ms)"),
                    (61, "Cache"),
                    (70, "Duration"),
                    (79, "\u{2502}")
                ]
            )
        );
        assert_eq!(row_text(&buffer, 2), format!("\u{2502}{}\u{2502}", " ".repeat(78)));
        assert_eq!(
            row_text(&buffer, 3),
            row_of(
                80,
                &[
                    (0, "\u{2502}"),
                    (2, ">"),
                    (5, "\u{2713}"),
                    (9, "app:build"),
                    (61, "Local"),
                    (73, "41 ms"),
                    (79, "\u{2502}")
                ]
            )
        );
        assert_eq!(
            row_text(&buffer, 6),
            row_of(
                80,
                &[
                    (0, "\u{2502}"),
                    (5, "\u{2713}"),
                    (9, "utils:build"),
                    (61, "Local"),
                    (72, "239 ms"),
                    (79, "\u{2502}")
                ]
            )
        );
        assert_eq!(row_text(&buffer, 21), format!("\u{2514}{rule}\u{2518}"));
        assert_eq!(row_text(&buffer, 22), "\u{2500}".repeat(80));
        assert_eq!(
            row_text(&buffer, 23),
            " q QUIT  r RERUN  ? HELP  \u{2191}\u{2193}   NAV  F FILTER  \u{23ce} OUTPUT              \u{2713} 4 4 total"
        );
    }

    #[test]
    fn every_cell_of_the_list_has_the_style_node_gives_it() {
        let buffer = draw(&state("217 ms"), None, 80, 24);
        let style = |x: u16, y: u16| (buffer[(x, y)].fg, buffer[(x, y)].bg, buffer[(x, y)].modifier);
        let plain = (Color::Reset, Color::Reset, Modifier::empty());

        // The border is green, the badge bold and reversed, the column titles dim.
        assert_eq!(style(0, 0), (Color::Green, Color::Reset, Modifier::empty()));
        assert_eq!(style(79, 10), (Color::Green, Color::Reset, Modifier::empty()));
        assert_eq!(style(2, 1), (Color::Reset, Color::Reset, Modifier::BOLD | Modifier::REVERSED));
        assert_eq!(style(6, 1), (Color::Reset, Color::Reset, Modifier::BOLD | Modifier::REVERSED));
        assert_eq!(style(8, 1), plain, "the title is plain");
        assert_eq!(style(61, 1), (Color::Reset, Color::Reset, Modifier::DIM));
        // The mark is plain, the icon box bold green over its five cells, the selected id bold and reversed.
        assert_eq!(style(2, 3), plain);
        assert_eq!(style(3, 3), (Color::Green, Color::Reset, Modifier::BOLD));
        assert_eq!(style(7, 3), (Color::Green, Color::Reset, Modifier::BOLD));
        assert_eq!(style(8, 3), plain);
        assert_eq!(style(9, 3), (Color::Reset, Color::Reset, Modifier::BOLD | Modifier::REVERSED));
        assert_eq!(style(17, 3), (Color::Reset, Color::Reset, Modifier::BOLD | Modifier::REVERSED));
        assert_eq!(style(18, 3), plain);
        assert_eq!(style(9, 4), plain, "an id that is not selected");
        assert_eq!(style(61, 3), plain, "`Local` is not dim for a hit");
        // The footer: a gray rule from the palette, keys bold white, labels dim, the summary dim.
        assert_eq!(style(0, 22), (Color::Indexed(8), Color::Reset, Modifier::empty()));
        assert_eq!(style(1, 23), (Color::Gray, Color::Reset, Modifier::BOLD));
        assert_eq!(style(3, 23), (Color::Reset, Color::Reset, Modifier::DIM));
        assert_eq!(style(68, 23), (Color::Reset, Color::Reset, Modifier::DIM));
        assert_eq!(style(71, 23), plain, "the space between the two summary parts");
        assert_eq!(style(72, 23), (Color::Reset, Color::Reset, Modifier::DIM));
    }

    #[test]
    fn the_quit_dialog_is_centred_with_the_half_rounded_up_and_drawn_over_the_list() {
        let buffer = draw(&state("217 ms"), Some(3), 80, 24);
        let bar = "\u{2500}".repeat(48);

        assert_eq!(cells_of(&buffer, 8, 15, 65), format!("\u{256d}{bar}\u{256e}"));
        assert_eq!(
            cells_of(&buffer, 10, 15, 65),
            "\u{2502}  Exiting in 3\u{2026}                                 \u{2502}"
        );
        assert_eq!(cells_of(&buffer, 12, 15, 65), "\u{2502}  Stay to explore the results interactively.    \u{2502}");
        assert_eq!(cells_of(&buffer, 14, 15, 65), "\u{2502}        Press q to exit, any key to stay        \u{2502}");
        assert_eq!(cells_of(&buffer, 16, 15, 65), format!("\u{2570}{bar}\u{256f}"));
        // The list stays around it.
        assert!(row_text(&buffer, 3).contains("app:build"));
        assert_eq!(row_text(&buffer, 8).chars().last(), Some('\u{2502}'));

        let style = |x: u16, y: u16| (buffer[(x, y)].fg, buffer[(x, y)].bg, buffer[(x, y)].modifier);
        let background = Color::Rgb(30, 30, 30);

        assert_eq!(style(15, 8), (Color::Cyan, background, Modifier::empty()));
        assert_eq!(style(16, 9), (Color::Reset, background, Modifier::empty()));
        assert_eq!(style(18, 10), (Color::Cyan, background, Modifier::BOLD));
        assert_eq!(style(30, 10), (Color::Cyan, background, Modifier::BOLD), "the ellipsis");
        assert_eq!(style(31, 10), (Color::Reset, background, Modifier::empty()));
        assert_eq!(style(18, 12), (Color::Reset, background, Modifier::DIM));
        assert_eq!(style(24, 14), (Color::Reset, background, Modifier::DIM));
        assert_eq!(style(30, 14), (Color::Gray, background, Modifier::BOLD | Modifier::DIM));
        assert_eq!(style(31, 14), (Color::Reset, background, Modifier::BOLD | Modifier::DIM));

        // 81x25 puts the dialog one column further right and the same row down (the half rounds up).
        let odd = draw(&state("217 ms"), Some(1), 81, 25);

        assert_eq!(cells_of(&odd, 8, 16, 66), format!("\u{256d}{bar}\u{256e}"));
        assert!(row_text(&odd, 10).contains("Exiting in 1\u{2026}"));
    }

    #[test]
    fn the_selection_pins_and_filters_change_the_rows_and_the_summary() {
        let mut model = state("217 ms");

        model.selected = 2;
        model.pins = [Some(0), Some(1)];

        let buffer = draw(&model, None, 80, 24);

        assert_eq!(row_text(&buffer, 3).chars().position(|c| c == '['), Some(19));
        assert!(row_text(&buffer, 4).contains("core:build [2]"));
        assert!(row_text(&buffer, 5).starts_with("\u{2502} >"));
        assert_eq!(buffer[(18, 3)].modifier, Modifier::DIM, "the pin label is dim, the id before it is not");
        assert_eq!(buffer[(17, 3)].modifier, Modifier::empty());

        // A text filter and the bar: the rows that match, the rule and the prompt in the last two rows of the panel.
        let mut model = state("217 ms");

        model.filter_active = true;
        model.filter_text = "co".to_owned();

        let buffer = draw(&model, None, 80, 24);

        assert!(
            row_text(&buffer, 3).contains("core:build")
                && row_text(&buffer, 4) == format!("\u{2502}{}\u{2502}", " ".repeat(78))
        );
        assert_eq!(row_text(&buffer, 19), format!("\u{2502}{}\u{2502}", "\u{2500}".repeat(78)));
        assert_eq!(row_text(&buffer, 20), row_of(80, &[(0, "\u{2502}"), (2, "/ co"), (79, "\u{2502}")]));
        assert_eq!(buffer[(6, 20)].modifier, Modifier::REVERSED, "the cursor");
        assert_eq!(buffer[(2, 20)].fg, Color::Gray);
        assert_eq!(buffer[(5, 19)].fg, Color::Indexed(8));

        model.status = super::super::state::Status::Failed;

        let buffer = draw(&model, None, 80, 24);

        assert!(row_text(&buffer, 23).ends_with("\u{2713} 4 4 total [failed]"), "{}", row_text(&buffer, 23));
        assert_eq!(buffer[(79 - 8, 23)].fg, Color::Yellow);
    }

    #[test]
    fn the_help_popup_is_the_height_of_its_text_or_four_fifths_of_the_screen() {
        let tall = help_box(120, 60);

        assert_eq!((tall.height, tall.viewport, tall.max_scroll()), (38, 30, 0), "it fits: no scrollbar");

        let popup = help_box(80, 24);

        assert_eq!((popup.left, popup.top, popup.width, popup.height), (14, 3, 52, 19));
        assert_eq!((popup.viewport, popup.max_scroll()), (11, 19));
        assert_eq!(help_box(120, 40).viewport, 24);
        assert_eq!(help_box(81, 25).left, 15, "the half rounds up");
    }

    #[test]
    fn the_scrollbar_thumb_is_measured_in_half_rows() {
        // 11 rows over 30: a thumb of round(22 * 11/30) = 8 halves (four rows) at the top, and at the bottom.
        let top = scrollbar(11, 30, 0);

        assert_eq!(top.iter().filter(|glyph| **glyph == "\u{2588}").count(), 4);
        assert_eq!(top[0], "\u{2588}");
        assert_eq!(top[10], "\u{2591}");

        let bottom = scrollbar(11, 30, 19);

        assert_eq!(bottom[0], "\u{2591}");
        assert_eq!(bottom[10], "\u{2588}");
    }

    #[test]
    fn the_help_popup_shows_the_shortcuts_the_scrollbar_and_the_footer() {
        let mut model = state("217 ms");

        model.help = Some(0);

        let buffer = draw(&model, None, 80, 24);

        assert_eq!(cells_of(&buffer, 5, 14, 66), format!("\u{2502}  KEYBOARD SHORTCUTS{}\u{2502}", " ".repeat(30)));
        assert_eq!(cells_of(&buffer, 3, 14, 66), format!("\u{256d}{}\u{256e}", "\u{2500}".repeat(50)));
        assert!(row_text(&buffer, 7).contains("\u{2500}\u{2500} NAVIGATION"));
        assert!(row_text(&buffer, 9).contains(" \u{2191}/k Move up             \u{2193}/j Move down"));
        assert_eq!(buffer[(64, 7)].symbol(), "\u{2588}");
        assert_eq!(buffer[(64, 17)].symbol(), "\u{2591}");
        assert!(row_text(&buffer, 19).contains("\u{2191}\u{2193} scroll ?/Esc close"));
        assert_eq!(cells_of(&buffer, 19, 28, 49), "\u{2191}\u{2193} scroll ?/Esc close");

        model.help = Some(19);

        let buffer = draw(&model, None, 80, 24);

        assert!(row_text(&buffer, 17).contains("? Toggle help"), "{}", row_text(&buffer, 17));
        assert_eq!(buffer[(64, 7)].symbol(), "\u{2591}");
        assert_eq!(buffer[(64, 17)].symbol(), "\u{2588}");
    }

    #[test]
    fn the_title_and_the_footer_must_fit_on_one_row() {
        let fits_at = |title: &str, columns: u16, rows: u16| {
            let model = state(title);

            fits(&model, columns, rows)
        };

        // The title has `columns - 30` cells: at 80 a ten-character duration fits and an eleven-character one wraps.
        assert!(fits_at("1 s 59 ms", 80, 24));
        assert!(fits_at("42 s 82 ms", 80, 24), "ten characters");
        assert!(!fits_at("42 s 821 ms", 80, 24), "eleven characters");
        // The footer needs room for the widest summary too (`[running]`).
        assert!(fits_at("217 ms", 78, 24));
        assert!(!fits_at("217 ms", 77, 24));
        assert!(!fits_at("5 ms", 60, 24));
        // Every task on its own row with the filter bar open, and the whole dialog on the screen.
        assert!(fits_at("5 ms", 80, 14));
        assert!(!fits_at("5 ms", 80, 13), "the help popup would have two rows of text");
        // Below the minimum Node shows a notice that does not depend on the run.
        assert!(fits_at("5 ms", 39, 24) && fits_at("5 ms", 80, 9) && fits_at("5 ms", 1, 1));
    }

    #[test]
    fn with_the_popup_and_the_quit_dialog_both_open_the_popup_is_on_top() {
        let mut model = state("217 ms");

        model.help = Some(0);

        let buffer = draw(&model, Some(3), 80, 24);

        assert!(!row_text(&buffer, 10).contains("Exiting in"), "{}", row_text(&buffer, 10));
        assert!(row_text(&buffer, 5).contains("KEYBOARD SHORTCUTS"));
    }

    #[test]
    fn a_row_with_a_pin_label_after_the_longest_id_must_fit_the_columns() {
        let fits_with = |id_length: usize, columns: u16| {
            let mut model = state("5 ms");

            model.rows[0].id = "a".repeat(id_length);

            fits(&model, columns, 24)
        };

        // 80 columns: 1 mark + 6 icon + id + 4 pin + 8 + 12 cache and duration + 4 frame = id + 35.
        assert!(fits_with(45, 80));
        assert!(!fits_with(46, 80));
    }

    #[test]
    fn a_terminal_below_the_minimum_gets_the_message_in_yellow() {
        let buffer = draw(&state("5 ms"), None, 30, 8);

        assert_eq!(row_text(&buffer, 3), " Terminal too small (30x8).");
        assert_eq!(row_text(&buffer, 4), " Minimum: 40x10");

        // One text, wrapped at the width: on one row when it fits, centred with the half rounded down.
        let wide = draw(&state("5 ms"), None, 100, 9);

        assert_eq!(row_text(&wide, 4), format!("{}Terminal too small (100x9). Minimum: 40x10", " ".repeat(29)));

        let narrow = draw(&state("5 ms"), None, 20, 5);

        assert_eq!(row_text(&narrow, 1), "Terminal too small");
        assert_eq!(row_text(&narrow, 2), "(20x5). Minimum:");
        assert_eq!(row_text(&narrow, 3), "40x10");
        assert_eq!(buffer[(1, 3)].fg, Color::Yellow);
        assert_eq!(buffer[(0, 0)].symbol(), " ");
    }

    #[test]
    fn a_frame_in_a_terminal_smaller_than_the_list_needs_never_draws_outside_the_buffer() {
        // The caller declines such sizes before the view starts; a resize can still reach them.
        for (columns, rows) in [(40, 10), (41, 12), (45, 13), (200, 11), (40, 50), (100, 10), (10, 3), (1, 1), (0, 0)] {
            for (help, quit, filter) in
                [(None, None, false), (Some(3), None, true), (None, Some(2), false), (Some(0), Some(1), true)]
            {
                let mut model = state("217 ms");

                model.help = help;
                model.filter_active = filter;
                model.filter_text = "a long text for the bar ".repeat(8);

                let _ = draw(&model, quit, columns, rows);
            }
        }
    }

    // ------------------------------------------------------------------------------------------- tasks that run

    use super::super::state::{Row, Settings};

    const SLOTS: Settings = Settings { slots: 3, auto_exit_seconds: 0 };

    fn run_state(ids: &[&str]) -> State {
        State::new(
            format!("target build for {} projects", ids.len()),
            ids.iter().map(|id| Row::pending(id)).collect(),
            SLOTS,
            std::time::Instant::now(),
        )
    }

    fn screen(state: &State, columns: u16, rows: u16) -> Vec<String> {
        let buffer = draw(state, None, columns, rows);

        (0..rows).map(|y| row_text(&buffer, y)).collect()
    }

    #[test]
    fn running_rows_show_the_spinner_and_the_time_pending_rows_a_dot_and_the_slots_panel_lists_the_running() {
        let mut state = run_state(&["app:build", "core:build", "docs:build", "utils:build"]);
        let begun = std::time::Instant::now();

        state.start_tasks(&[0, 1, 2], begun);
        state.tick(begun + std::time::Duration::from_millis(1234));
        state.frame = 3;

        let rows = screen(&state, 80, 24);

        assert!(rows[1].contains("Running target build for 4 projects..."), "{}", rows[1]);
        assert_eq!(
            rows[3],
            row_of(
                80,
                &[
                    (0, "\u{2502}"),
                    (2, ">"),
                    (5, "\u{2838}"),
                    (9, "app:build"),
                    (65, "\u{2026}"),
                    (68, "1 s 234 ms"),
                    (79, "\u{2502}")
                ]
            ),
            "{}",
            rows[3]
        );
        assert!(
            rows[6].contains("\u{b7}   utils:build") && rows[6].ends_with("\u{2026}           \u{2026} \u{2502}"),
            "{}",
            rows[6]
        );

        // The panel: a rule across, a blank row, the three slots, a blank row, the border.
        assert_eq!(rows[15], format!("\u{2502}{}\u{2502}", "\u{2500}".repeat(78)));
        assert!(
            rows[17].contains("app:build") && rows[18].contains("core:build") && rows[19].contains("docs:build"),
            "{rows:?}"
        );
        assert!(rows[17].contains('>') && !rows[18].contains('>'), "the selected row is marked in the panel too");
        assert!(rows[21].starts_with('\u{2514}'));
        assert!(rows[23].ends_with("\u{25f7} 3 4 total"), "{}", rows[23]);
        assert!(rows[23].starts_with(" q QUIT  ? HELP  \u{2191}\u{2193}   NAV  / FILTER  F STATUS  \u{23ce} OUTPUT"));
    }

    #[test]
    fn a_slot_with_nothing_to_run_waits_and_a_single_task_has_no_panel() {
        let mut state = run_state(&["app:build", "core:build", "docs:build"]);
        let begun = std::time::Instant::now();

        state.start_tasks(&[0], begun);

        // One running and two pending: still three slots' worth of work.
        let rows = screen(&state, 80, 24);

        assert!(
            rows[17].contains("app:build")
                && rows[18].contains("Waiting for task...")
                && rows[19].contains("Waiting for task..."),
            "{rows:?}"
        );

        // Nothing waits and one runs: its row above is all there is.
        state.start_tasks(&[1, 2], begun);
        state.end_task(1, Phase::Success, 5);
        state.end_task(2, Phase::Success, 5);

        let rows = screen(&state, 80, 24);

        assert!(rows.iter().all(|row| !row.contains("Waiting for task...")));
        assert!(!rows.iter().any(|row| row.starts_with("\u{2502}\u{2500}")), "{rows:?}");

        let mut single = run_state(&["only:build"]);

        single.start_tasks(&[0], begun);
        assert!(screen(&single, 80, 24).iter().all(|row| !row.starts_with("\u{2502}\u{2500}")), "one task, no panel");
    }

    #[test]
    fn the_border_is_white_while_the_run_goes_and_red_or_green_once_it_is_over() {
        let mut state = run_state(&["a:build", "b:build"]);
        let begun = std::time::Instant::now();
        let border = |state: &State| draw(state, None, 80, 24)[(0, 0)].fg;

        assert_eq!(border(&state), Color::Gray);

        state.start_tasks(&[0, 1], begun);
        state.end_task(0, Phase::Success, 5);
        state.end_task(1, Phase::Failure, 5);
        assert_eq!(border(&state), Color::Gray, "a failure alone does not turn it red");

        state.mark_done(begun);
        assert_eq!(border(&state), Color::Red);

        let mut clean = run_state(&["a:build"]);

        clean.start_tasks(&[0], begun);
        clean.end_task(0, Phase::Success, 5);
        clean.mark_done(begun);
        assert_eq!(border(&clean), Color::Green);
    }

    #[test]
    fn a_footer_that_does_not_fit_puts_the_hints_on_lines_two_rows_apart_and_the_summary_on_the_first() {
        let mut state = run_state(&["a:build", "b:build", "c:build", "d:build"]);
        let begun = std::time::Instant::now();

        state.start_tasks(&[0, 1, 2], begun);
        state.end_task(0, Phase::Success, 5);
        state.end_task(1, Phase::Success, 5);
        state.end_task(2, Phase::Failure, 5);
        state.start_tasks(&[3], begun);
        state.end_task(3, Phase::Success, 5);
        state.mark_done(begun);
        state.selected = 2;

        let rows = screen(&state, 80, 24);

        assert!(rows[19].chars().all(|c| c == '\u{2500}'), "the rule: {}", rows[19]);
        assert_eq!(rows[20], " q QUIT  r RERUN  R RETRY  ? HELP  \u{2191}\u{2193}   NAV  F FILTER           \u{2713} 3 \u{2717} 1 4 total");
        assert_eq!((rows[21].as_str(), rows[22].as_str()), ("", ""), "the flex row's gap is two rows");
        assert_eq!(rows[23], " \u{23ce} OUTPUT");
        assert!(rows[18].starts_with('\u{2514}'), "the panel's lower border: {}", rows[18]);

        // The selection on a task that passed: no `R RETRY`, and the six hints fit on one line.
        state.selected = 0;

        let rows = screen(&state, 80, 24);

        assert!(rows[23].starts_with(" q QUIT  r RERUN  ? HELP  \u{2191}\u{2193}   NAV  F FILTER  \u{23ce} OUTPUT "));
        assert!(
            rows[23].ends_with("  \u{2713} 3 \u{2717} 1 4 total") && rows[23].chars().count() == 79,
            "{}",
            rows[23]
        );
    }

    #[test]
    fn what_a_run_needs_of_the_screen_is_checked_before_it_starts() {
        let state = run_state(&["app:build", "core:build", "docs:build", "utils:build"]);

        assert!(fits_run(&state, 80, 24) && fits_run(&state, 120, 40) && fits_run(&state, 100, 30));
        // The title with a ten-character duration, and the footer's lines, and the rows of the panel, the slots and the bar.
        assert!(!fits_run(&state, 60, 24), "the title would wrap");
        assert!(!fits_run(&state, 80, 20), "no room for the slots' panel, the filter bar and the footer's lines");
        assert!(!fits_run(&state, 80, 13), "the help popup would be too short");
        // Below the minimum Node shows a notice that does not depend on the run.
        assert!(fits_run(&state, 30, 8));

        let long = run_state(&[&"a".repeat(46)]);

        assert!(fits_run(&long, 120, 40) && !fits_run(&long, 80, 24), "the row with a pin label must fit");
    }

    #[test]
    fn a_frame_of_a_run_never_draws_outside_the_buffer_whatever_the_size() {
        let mut state = run_state(&["a:build", "b:build", "c:build", "d:build"]);
        let begun = std::time::Instant::now();

        state.start_tasks(&[0, 1, 2], begun);
        state.filter_active = true;
        state.filter_text = "x".repeat(200);

        for (columns, rows) in [(40, 10), (41, 12), (45, 13), (200, 11), (40, 50), (100, 10), (10, 3), (1, 1), (0, 0)] {
            let _ = draw(&state, Some(2), columns, rows);
        }
    }

    /// The header of the compact list at every width from 100 to 200 columns and seven titles (running, and done with durations
    /// of 4 to 11 characters), as Node's own layout draws it: the rows between the borders, trailing spaces dropped.
    #[test]
    fn the_compact_header_is_laid_out_as_node_lays_it_out() {
        #[derive(serde::Deserialize)]
        struct Case {
            columns: u16,
            title: String,
            width: usize,
            rows: Vec<String>,
        }

        let cases: Vec<Case> = serde_json::from_str(include_str!("../../../tests/fixtures/compact_header_corpus.json"))
            .expect("the corpus");

        assert_eq!(cases.len(), 707);

        let mut wrong = Vec::new();

        for case in &cases {
            // The output panel shows text (a scroll view without a bar): the terminal's width is its basis.
            let wanted = (f32::from(case.columns) * 0.4).floor();
            let panel = wanted
                + ((f32::from(case.columns) - wanted - f32::from(case.columns)) / (wanted + f32::from(case.columns)))
                    * wanted;
            let (items, height) = compact_header(panel, &case.title);
            let mut rows: Vec<Vec<char>> = vec![vec![' '; case.width.saturating_sub(2)]; usize::from(height)];

            for (x, row, text, _) in items {
                // `x` counts from the first column inside the border.
                for (offset, character) in text.chars().enumerate() {
                    if let Some(cell) =
                        rows.get_mut(usize::from(row)).and_then(|line| line.get_mut(usize::from(x) + offset))
                    {
                        *cell = character;
                    }
                }
            }

            let rows: Vec<String> =
                rows.into_iter().map(|row| row.into_iter().collect::<String>().trim_end().to_owned()).collect();

            if rows != case.rows || usize::from(panel.round() as u16) != case.width {
                wrong.push(format!(
                    "{} columns, {:?}\n  node {:?} ({} wide)\n  here {:?} ({})",
                    case.columns,
                    case.title,
                    case.rows,
                    case.width,
                    rows,
                    panel.round()
                ));
            }
        }

        assert!(
            wrong.is_empty(),
            "{} of 707 differ:\n{}",
            wrong.len(),
            wrong.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
        );
    }

    /// A running run with `core` printing, in the split view or fullscreen, drawn at a size.
    fn panel_state(view: View, focus: Focus) -> State {
        let mut state = run_state(&["app:build", "core:build", "docs:build", "utils:build"]);
        let text: String = (1..=120)
            .map(|n| format!("core: \u{1b}[32mline\u{1b}[0m {n:03} \u{2014} \u{65e5}\u{672c}\u{8a9e}\n"))
            .collect();

        state.start_tasks(&[0, 1, 2], std::time::Instant::now());
        state.end_task(2, Phase::Success, 5);
        state.set_output(1, text);
        state.selected = 1;
        state.view = view;
        state.focus = focus;

        state
    }

    #[test]
    fn the_split_and_the_fullscreen_frames_are_drawn_at_every_size_without_leaving_the_buffer() {
        for view in [View::Split, View::Fullscreen] {
            for focus in [Focus::Output, Focus::Tasks] {
                for columns in (40..=170).step_by(3) {
                    for rows in (10..=48).step_by(3) {
                        let mut state = panel_state(view, focus);

                        state.sync_output(output_size(&state, columns, rows));
                        state.filter_active = rows % 2 == 0;
                        state.sync_output(output_size(&state, columns, rows));

                        // Nothing panics and every cell is inside the buffer: `Buffer::empty` has no other room.
                        let buffer = draw(&state, None, columns, rows);

                        assert_eq!(buffer.area, Rect::new(0, 0, columns, rows));
                    }
                }
            }
        }
    }

    #[test]
    fn the_output_panel_is_a_heavy_bordered_box_with_the_task_the_hint_and_the_text() {
        let mut state = panel_state(View::Split, Focus::Output);

        state.sync_output(output_size(&state, 120, 40));
        // The app puts the window back at the top right after it mounted the panel.
        state.pane.as_mut().expect("mounted").scroll_to_top();

        let rows = screen(&state, 120, 40);

        assert!(rows[0].starts_with("\u{250c}"), "{}", rows[0]);
        assert!(rows[0].contains("\u{250f} \u{2022} core:build \u{2501}"), "{}", rows[0]);
        assert!(rows[0].ends_with(" 0 ms \u{2513}"), "{}", rows[0]);
        assert!(rows[2].contains("\u{2503}  core: line 001 \u{2014} "), "{}", rows[2]);
        assert!(rows[37].contains("\u{2517} \u{23ce} FULLSCREEN  i INPUT  f FOLLOW \u{2501}"), "{}", rows[37]);
        assert!(
            rows[2].ends_with("\u{2588}\u{2503}"),
            "the scrollbar is in the last column inside the border: {}",
            rows[2]
        );

        // Unfocused, the border is light and the hint says how to get in.
        state.focus = Focus::Tasks;

        let rows = screen(&state, 120, 40);

        assert!(rows[0].contains("\u{250c} \u{2022} core:build"), "{}", rows[0]);
        assert!(rows[37].contains("<tab> or <enter> to focus"), "{}", rows[37]);
    }

    #[test]
    fn the_split_view_needs_room_for_the_widest_row_and_while_the_run_goes_for_the_waiting_row() {
        let mut state = run_state(&["app:build", "core:build", "docs:build", "utils:build"]);

        assert!(split_fits(&state, 120, 40));
        assert!(!split_fits(&state, 99, 40), "the stacked layout is a later slice's");
        assert!(!split_fits(&state, 120, 14), "the compact list would have to scroll");
        // The list is 28 columns wide at 100: its slots' panel's `Waiting for task...` row does not fit, so Node wraps it.
        assert!(!split_fits(&state, 100, 40));
        assert!(split_fits(&state, 107, 40));

        state.done = true;
        assert!(split_fits(&state, 100, 40), "a finished run has no slots' panel");

        let long = run_state(&["@visulima/storybook-addon-docs:build", "@visulima/task-runner-client:build"]);

        assert!(!split_fits(&long, 120, 40), "an id this long does not fit beside the panel");
    }
}
