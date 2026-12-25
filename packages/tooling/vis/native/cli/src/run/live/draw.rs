//! The frame of the live view as a pure function: a model, a size and a clock reading go in, cells come out.
//!
//! Every position and style here is measured from Node's renderer (`tests/run_tui/captures/cached-view`, and the
//! `cached-probe` sizes listed in `docs/run-tui-rebuild.md`), not read off its source: columns count terminal cells; the
//! list panel is a single green border (the run is done and none failed); a row is the selection mark at column 2, the
//! icon box (6 wide, `  ✓  ` bold green) at column 3, the id at column 9, then the cache label and the duration, right
//! aligned in boxes 8 and 12 wide that end 2 columns inside the border. The footer is a separator row (`38;5;8`) and
//! one row of hints, a key in bold white and its label dim, with the status summary right aligned. The quit dialog is
//! 50 wide and 9 tall, centred on the whole screen with the half rounded up, drawn over the list on `#1e1e1e`.
//!
//! What this module does not draw (the caller declines before the view starts, see [`fits`]): a title that wraps, a
//! footer that wraps, a list that scrolls, a terminal with no room for the dialog. A resize after the start can
//! reach those; the frame then degrades (cells are clipped, never out of the buffer) and the rows that differ are the
//! ones the slice plan lists for the resize slice.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

/// The smallest terminal the view draws (`MIN_VIEWPORT_WIDTH`, `MIN_VIEWPORT_HEIGHT` of the Node app).
pub(super) const MIN_COLUMNS: u16 = 40;
pub(super) const MIN_ROWS: u16 = 10;

const DIALOG_WIDTH: u16 = 50;
const DIALOG_HEIGHT: u16 = 9;
/// `STATUS_ICON_WIDTH` and `DURATION_COLUMN_WIDTH` of the task list (the cache column is 8 wide, `Local` right aligned).
const ICON_BOX: u16 = 6;
const DURATION_BOX: u16 = 12;

/// The hints of a finished run when the selected task did not fail: key, label, and the spaces between them.
const HINTS: [(&str, &str, usize); 6] = [
    ("q", "QUIT", 1),
    ("r", "RERUN", 1),
    ("?", "HELP", 1),
    // Node measures the two arrows as four columns and puts its one-column gap after that: three spaces are drawn.
    ("\u{2191}\u{2193}", "NAV", 3),
    ("F", "FILTER", 1),
    ("\u{23ce}", "OUTPUT", 1),
];
/// The columns between two hints.
const HINT_GAP: usize = 2;

/// One task row.
pub(super) struct Row {
    pub(super) id: String,
    /// `formatMs` of how long the task took.
    pub(super) duration: String,
}

/// What a frame shows.
pub(super) struct Model {
    /// `Completed target build for 4 projects (217 ms)`.
    pub(super) title: String,
    pub(super) rows: Vec<Row>,
    /// Tasks read from the cache (all of them: this view draws only runs of hits).
    pub(super) cached: usize,
    pub(super) total: usize,
    pub(super) selected: usize,
    /// The quit dialog is open, with this many seconds left.
    pub(super) countdown: Option<u64>,
}

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

fn hint_key() -> Style {
    Style::new().fg(Color::Gray).add_modifier(Modifier::BOLD)
}

/// The width of the status summary at the right of the footer: `✓ <cached> <total> total`.
fn summary_width(cached: usize, total: usize) -> usize {
    format!("\u{2713} {cached} {total} total").chars().count()
}

/// The width of the hints with the gaps between them.
fn hints_width() -> usize {
    HINTS.iter().map(|(key, label, gap)| key.chars().count() + gap + label.chars().count()).sum::<usize>()
        + HINT_GAP * (HINTS.len() - 1)
}

/// Whether Node draws this model on one screen of `columns` x `rows` the way [`render`] does: the title on one row
/// (`columns - 30` cells are left for it), the hints and the summary on one row (one column of padding at each end of
/// both), every task on its own row without a scrollbar, and room for the whole dialog.
pub(super) fn fits(model: &Model, columns: u16, rows: u16) -> bool {
    let columns = usize::from(columns);
    let longest_id = model.rows.iter().map(|row| row.id.chars().count()).max().unwrap_or(0);

    columns >= usize::from(MIN_COLUMNS)
        && rows >= DIALOG_HEIGHT + 3
        && model.title.chars().count() + 30 <= columns
        && hints_width() + summary_width(model.cached, model.total) + 4 <= columns
        && model.rows.len() + 7 <= usize::from(rows)
        && longest_id + 28 < columns
        && model.rows.iter().all(|row| row.duration.chars().count() < usize::from(DURATION_BOX))
}

/// Draws `model` over the whole of `area` (a buffer as large as the terminal).
pub(super) fn render(model: &Model, area: Rect, buffer: &mut Buffer) {
    if area.width < MIN_COLUMNS || area.height < MIN_ROWS {
        too_small(area, buffer);

        return;
    }

    let (columns, rows) = (area.width, area.height);

    panel(model, columns, rows, buffer);
    footer(model, columns, rows, buffer);

    if let Some(seconds) = model.countdown {
        dialog(seconds, columns, rows, buffer);
    }
}

/// Writes `text` at a cell; what lies outside the buffer is clipped.
fn put(buffer: &mut Buffer, x: u16, y: u16, text: &str, style: Style) {
    if x < buffer.area.width && y < buffer.area.height {
        buffer.set_string(x, y, text, style);
    }
}

/// The task list panel: border, header row, blank row, one row per task.
fn panel(model: &Model, columns: u16, rows: u16, buffer: &mut Buffer) {
    let border = Style::new().fg(Color::Green);
    let bottom = rows - 3;

    put(buffer, 0, 0, &format!("\u{250c}{}\u{2510}", "\u{2500}".repeat(usize::from(columns) - 2)), border);
    put(buffer, 0, bottom, &format!("\u{2514}{}\u{2518}", "\u{2500}".repeat(usize::from(columns) - 2)), border);

    for y in 1..bottom {
        put(buffer, 0, y, "\u{2502}", border);
        put(buffer, columns - 1, y, "\u{2502}", border);
    }

    // The header: the badge, the title, and the two column titles.
    put(buffer, 2, 1, " VIS ", Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED));
    put(buffer, 7, 1, &format!(" {}", model.title), Style::new());
    put(buffer, columns - 19, 1, "Cache", dim());
    put(buffer, columns - 10, 1, "Duration", dim());

    for (index, row) in model.rows.iter().enumerate() {
        let y = 3 + index as u16;

        if y >= bottom {
            break;
        }

        let selected = index == model.selected;

        put(buffer, 2, y, if selected { ">" } else { " " }, Style::new());
        put(buffer, 3, y, "  \u{2713}  ", Style::new().fg(Color::Green).add_modifier(Modifier::BOLD));
        put(
            buffer,
            3 + ICON_BOX,
            y,
            &row.id,
            if selected { Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED) } else { Style::new() },
        );

        // The boxes end 2 columns inside the border: 1 of border and 1 of padding.
        let duration_end = columns - 2;
        let cache_end = duration_end - DURATION_BOX;

        put(buffer, cache_end - 5, y, "Local", Style::new());
        put(buffer, duration_end - row.duration.chars().count() as u16, y, &row.duration, Style::new());
    }
}

/// The separator, the hints and the status summary.
fn footer(model: &Model, columns: u16, rows: u16, buffer: &mut Buffer) {
    put(buffer, 0, rows - 2, &"\u{2500}".repeat(usize::from(columns)), Style::new().fg(Color::Indexed(8)));

    let y = rows - 1;
    let mut x = 1_u16;

    for (index, (key, label, gap)) in HINTS.iter().enumerate() {
        if index > 0 {
            x += HINT_GAP as u16;
        }

        put(buffer, x, y, key, hint_key());
        x += key.chars().count() as u16 + *gap as u16;
        put(buffer, x, y, label, dim());
        x += label.chars().count() as u16;
    }

    // `✓ <cached>` and `<total> total`, one space apart, ending one column inside the right edge.
    let cached = format!("\u{2713} {}", model.cached);
    let total = format!("{} total", model.total);
    let start = columns - 1 - (cached.chars().count() + 1 + total.chars().count()) as u16;

    put(buffer, start, y, &cached, dim());
    put(buffer, start + cached.chars().count() as u16 + 1, y, &total, dim());
}

/// The quit dialog: `Exiting in N…`, a line of text and the hint to quit or stay.
fn dialog(seconds: u64, columns: u16, rows: u16, buffer: &mut Buffer) {
    let background = Color::Rgb(30, 30, 30);
    let base = Style::new().bg(background);
    let border = base.fg(Color::Cyan);
    let width = DIALOG_WIDTH.min(columns);
    let height = DIALOG_HEIGHT.min(rows);
    // The half is rounded up: 80x24 puts the top at row 8 and the left at column 15; 81x25 at 8 and 16.
    let left = (columns - width).div_ceil(2);
    let top = (rows - height).div_ceil(2);

    for y in top..top + height {
        for x in left..left + width {
            let cell = &mut buffer[(x, y)];

            cell.reset();
            cell.set_symbol(" ");
            cell.set_style(base);
        }
    }

    let inner = usize::from(width) - 2;

    put(buffer, left, top, &format!("\u{256d}{}\u{256e}", "\u{2500}".repeat(inner)), border);
    put(buffer, left, top + height - 1, &format!("\u{2570}{}\u{256f}", "\u{2500}".repeat(inner)), border);

    for y in top + 1..top + height - 1 {
        put(buffer, left, y, "\u{2502}", border);
        put(buffer, left + width - 1, y, "\u{2502}", border);
    }

    // Content starts two columns inside the border, below a blank row.
    let text_x = left + 3;

    put(
        buffer,
        text_x,
        top + 2,
        &format!("Exiting in {seconds}\u{2026}"),
        base.fg(Color::Cyan).add_modifier(Modifier::BOLD),
    );
    put(buffer, text_x, top + 4, "Stay to explore the results interactively.", base.add_modifier(Modifier::DIM));

    // The footer is centred in the inner width; the keys are bold white inside dim text, and the text between them is
    // bold as well (as captured).
    let pieces: [(&str, Style); 5] = [
        ("Press ", base.add_modifier(Modifier::DIM)),
        ("q", base.fg(Color::Gray).add_modifier(Modifier::BOLD | Modifier::DIM)),
        (" to exit, ", base.add_modifier(Modifier::BOLD | Modifier::DIM)),
        ("any key", base.fg(Color::Gray).add_modifier(Modifier::BOLD | Modifier::DIM)),
        (" to stay", base.add_modifier(Modifier::BOLD | Modifier::DIM)),
    ];
    let text_width: usize = pieces.iter().map(|(text, _)| text.chars().count()).sum();
    let mut x = left + 1 + (inner.saturating_sub(text_width) / 2) as u16;

    for (text, style) in pieces {
        put(buffer, x, top + 6, text, style);
        x += text.chars().count() as u16;
    }
}

/// `Terminal too small (WxH).` and `Minimum: 40x10`, in yellow, centred (Node's message, measured at 30x8: the lines are
/// left aligned in a box as wide as the first line with its trailing space, which is centred with the half rounded
/// down). Only reached by a resize below the minimum after the view started.
fn too_small(area: Rect, buffer: &mut Buffer) {
    let first = format!("Terminal too small ({}x{}). ", area.width, area.height);
    let second = format!("Minimum: {MIN_COLUMNS}x{MIN_ROWS}");
    let style = Style::new().fg(Color::Yellow);
    let width = first.chars().count().max(second.chars().count()) as u16;
    let left = area.width.saturating_sub(width) / 2;
    let top = area.height.saturating_sub(2) / 2;

    put(buffer, left, top, &first, style);
    put(buffer, left, top + 1, &second, style);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(title_duration: &str, countdown: Option<u64>) -> Model {
        let row = |id: &str, duration: &str| Row { id: id.to_owned(), duration: duration.to_owned() };

        Model {
            title: format!("Completed target build for 4 projects ({title_duration})"),
            rows: vec![
                row("app:build", "41 ms"),
                row("core:build", "78 ms"),
                row("docs:build", "83 ms"),
                row("utils:build", "239 ms"),
            ],
            cached: 4,
            total: 4,
            selected: 0,
            countdown,
        }
    }

    fn draw(model: &Model, columns: u16, rows: u16) -> Buffer {
        let area = Rect::new(0, 0, columns, rows);
        let mut buffer = Buffer::empty(area);

        render(model, area, &mut buffer);

        buffer
    }

    fn row_text(buffer: &Buffer, y: u16) -> String {
        (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>().trim_end().to_owned()
    }

    /// The cells `from` to `to` (exclusive) of a row.
    fn cells(buffer: &Buffer, y: u16, from: u16, to: u16) -> String {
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
        let buffer = draw(&model("217 ms", None), 80, 24);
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
        let buffer = draw(&model("217 ms", None), 80, 24);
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
        let buffer = draw(&model("217 ms", Some(3)), 80, 24);
        let bar = "\u{2500}".repeat(48);

        assert_eq!(cells(&buffer, 8, 15, 65), format!("\u{256d}{bar}\u{256e}"));
        assert_eq!(
            cells(&buffer, 10, 15, 65),
            "\u{2502}  Exiting in 3\u{2026}                                 \u{2502}"
        );
        assert_eq!(cells(&buffer, 12, 15, 65), "\u{2502}  Stay to explore the results interactively.    \u{2502}");
        assert_eq!(cells(&buffer, 14, 15, 65), "\u{2502}        Press q to exit, any key to stay        \u{2502}");
        assert_eq!(cells(&buffer, 16, 15, 65), format!("\u{2570}{bar}\u{256f}"));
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
        let odd = draw(&model("217 ms", Some(1)), 81, 25);

        assert_eq!(cells(&odd, 8, 16, 66), format!("\u{256d}{bar}\u{256e}"));
        assert!(row_text(&odd, 10).contains("Exiting in 1\u{2026}"));
    }

    #[test]
    fn the_title_and_the_footer_must_fit_on_one_row() {
        // The title has `columns - 30` cells: at 80 a ten-character duration fits and an eleven-character one wraps.
        assert!(fits(&model("1 s 59 ms", None), 80, 24));
        assert!(fits(&model("42 s 82 ms", None), 80, 24), "ten characters");
        assert!(!fits(&model("42 s 821 ms", None), 80, 24), "eleven characters");
        assert!(fits(&model("217 ms", None), 76, 24));
        assert!(!fits(&model("217 ms", None), 75, 24));
        // The hints and the summary need 68 columns (and the title needs more).
        assert!(!fits(&model("5 ms", None), 60, 24));
        // Every task on its own row, and the whole dialog on the screen.
        assert!(fits(&model("5 ms", None), 80, 12));
        assert!(!fits(&model("5 ms", None), 80, 11), "no room for the nine rows of the dialog");
        assert!(!fits(&model("5 ms", None), 39, 24));
    }

    #[test]
    fn a_terminal_below_the_minimum_gets_the_message_in_yellow() {
        let buffer = draw(&model("5 ms", None), 30, 8);

        assert_eq!(row_text(&buffer, 3), " Terminal too small (30x8).");
        assert_eq!(row_text(&buffer, 4), " Minimum: 40x10");
        assert_eq!(buffer[(1, 3)].fg, Color::Yellow);
        assert_eq!(buffer[(0, 0)].symbol(), " ");
    }

    #[test]
    fn a_frame_in_a_terminal_smaller_than_the_list_needs_never_draws_outside_the_buffer() {
        // The caller declines such sizes before the view starts; a resize can still reach them.
        for (columns, rows) in [(40, 10), (41, 12), (45, 13), (200, 11)] {
            let _ = draw(&model("217 ms", Some(2)), columns, rows);
        }
    }
}
