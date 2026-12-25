//! What the output panel shows and how it scrolls: Node's `OutputPanel` and the `ScrollView` of the component library, as
//! far as a terminal run reaches them.
//!
//! The scroll view is a small state machine, and its quirks are the behaviour. It keeps an offset, the height of its content
//! and the height of its window. When the content's height changes it decides, **before** it takes the new height, whether the
//! window was at the bottom (within `followThreshold`, 3 rows, of the old bottom): if the view is following, was at the
//! bottom and the content grew, it moves to the new bottom; otherwise it only clamps the offset. Two things follow that look
//! like bugs and are reproduced:
//!
//! - A panel opened on output that already overflows is drawn at its top, although the bottom title says `f FOLLOW`:
//!   the app calls `scrollTo(saved offset)` (0) right after it mounted the panel, which undoes the jump to the bottom the
//!   first measurement made. From then on the window is more than 3 rows above the bottom, so output that arrives does not
//!   move it.
//! - `f` (turning follow on), `End`, and anything that remounts the panel (fullscreen, back) jump to the bottom.

use ratatui::style::Style;

use super::rich;

/// How close to the bottom (in rows) the window may be and still count as being at it (`followThreshold`).
const FOLLOW_THRESHOLD: i64 = 3;

/// Which of Node's three layouts the view is in (`viewMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum View {
    #[default]
    List,
    /// The list and the output panel side by side.
    Split,
    /// The output panel alone.
    Fullscreen,
}

/// The panel of a split view that has the keys (`focusedPanel`; the service dock is not a terminal run's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Focus {
    #[default]
    Tasks,
    Output,
}

/// The scroll view of the output panel: its offset, the height of its content and of its window.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) struct Pane {
    pub(super) offset: usize,
    pub(super) content: usize,
    pub(super) viewport: usize,
}

impl Pane {
    /// `getBottomOffset`: how far the content can scroll.
    pub(super) fn bottom(&self) -> usize {
        self.content.saturating_sub(self.viewport)
    }

    /// `scrollBy`: clamped to the content.
    pub(super) fn scroll_by(&mut self, rows: i64) {
        self.offset = (self.offset as i64 + rows).clamp(0, self.bottom() as i64) as usize;
    }

    /// `scrollTo`.
    pub(super) fn scroll_to(&mut self, offset: usize) {
        self.offset = offset.min(self.bottom());
    }

    pub(super) fn scroll_to_bottom(&mut self) {
        self.offset = self.bottom();
    }

    pub(super) fn scroll_to_top(&mut self) {
        self.offset = 0;
    }

    /// The content's height became `new` (the callback of `ScrollView`): follow to the new bottom when following, when the window
    /// was within the threshold of the old bottom and the content grew; otherwise keep the window inside the content.
    pub(super) fn content_changed(&mut self, new: usize, follow: bool) {
        let near = self.offset as i64 >= self.bottom() as i64 - FOLLOW_THRESHOLD;
        let grew = new > self.content;

        self.content = new;

        if (follow && near && grew) || self.offset > self.bottom() {
            self.offset = self.bottom();
        }
    }

    /// Whether the panel draws a scrollbar: the content is taller than the window.
    pub(super) fn has_bar(&self) -> bool {
        self.viewport > 0 && self.content > self.viewport
    }
}

/// A stretch of one row with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Run {
    pub(super) text: String,
    pub(super) width: u16,
    pub(super) style: Style,
}

/// The rows of the task whose panel is on screen, wrapped to the panel's width.
pub(super) struct Shown {
    pub(super) row: usize,
    pub(super) version: u64,
    /// The panel's width and the height of the window it was laid out for.
    pub(super) panel_width: u16,
    pub(super) viewport: usize,
    pub(super) rows: Vec<Vec<Run>>,
}

/// The text of a task as rows of runs for a panel `panel_width` wide with a window of `viewport` rows: wrapped to the panel less
/// its border and padding, and one column less when the window has to scroll (the bar takes it).
pub(super) fn layout(text: &str, panel_width: u16, viewport: usize) -> Vec<Vec<Run>> {
    // No output is no text at all (not one empty row): the window is empty and has nothing to scroll.
    if text.is_empty() {
        return Vec::new();
    }

    let inner = usize::from(panel_width).saturating_sub(2);
    let parsed = rich::parse(text);
    let mut rows = rich::wrap(&parsed, inner.saturating_sub(4));

    if viewport > 0 && rows.len() > viewport {
        rows = rich::wrap(&parsed, inner.saturating_sub(5));
    }

    rows.into_iter().map(runs).collect()
}

/// Merges the cells of a row into runs of one style.
fn runs(row: rich::Line) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();

    for cell in row {
        match runs.last_mut() {
            Some(last) if last.style == cell.style => {
                last.text.push_str(&cell.text);
                last.width += cell.width;
            }
            _ => runs.push(Run { text: cell.text, width: cell.width, style: cell.style }),
        }
    }

    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(content: usize, viewport: usize) -> Pane {
        Pane { offset: 0, content, viewport }
    }

    #[test]
    fn scrolling_stays_inside_the_content() {
        let mut pane = pane(50, 10);

        pane.scroll_by(-5);
        assert_eq!(pane.offset, 0);
        pane.scroll_by(12);
        assert_eq!(pane.offset, 12);
        pane.scroll_by(100);
        assert_eq!(pane.offset, 40);
        pane.scroll_to_top();
        assert_eq!(pane.offset, 0);
        pane.scroll_to_bottom();
        assert_eq!(pane.offset, 40);
    }

    #[test]
    fn a_window_at_the_bottom_follows_growing_content_and_one_above_it_does_not() {
        let mut following = Pane { offset: 40, content: 50, viewport: 10 };

        following.content_changed(60, true);
        assert_eq!(following.offset, 50);

        // Within three rows of the bottom still counts.
        let mut near = Pane { offset: 37, content: 50, viewport: 10 };

        near.content_changed(60, true);
        assert_eq!(near.offset, 50);

        let mut above = Pane { offset: 36, content: 50, viewport: 10 };

        above.content_changed(60, true);
        assert_eq!(above.offset, 36);

        let mut paused = Pane { offset: 40, content: 50, viewport: 10 };

        paused.content_changed(60, false);
        assert_eq!(paused.offset, 40);
    }

    #[test]
    fn shrinking_content_clamps_the_offset() {
        let mut pane = Pane { offset: 40, content: 50, viewport: 10 };

        pane.content_changed(30, true);
        assert_eq!(pane.offset, 20);
    }

    #[test]
    fn a_panel_that_is_mounted_follows_to_the_bottom_and_the_app_then_puts_it_back_at_the_top() {
        let mut pane = Pane { offset: 0, content: 0, viewport: 34 };

        pane.content_changed(82, true);
        assert_eq!(pane.offset, 48, "the first measurement jumps to the bottom");
        pane.scroll_to(0);
        pane.content_changed(122, true);
        assert_eq!(pane.offset, 0, "later output does not move a window that is more than three rows from the bottom");
    }

    #[test]
    fn the_layout_leaves_a_column_for_the_scrollbar_only_when_it_is_drawn() {
        let line = "x".repeat(30);
        let short = layout(&line, 40, 10);

        assert_eq!(short.len(), 1);

        let wrapped = layout(&format!("{line}\n{line}\n{line}\n{line}"), 40, 3);

        assert!(wrapped.iter().all(|row| row.iter().map(|run| usize::from(run.width)).sum::<usize>() <= 33));
    }
}

#[cfg(test)]
mod cost {
    use super::*;

    /// The most a task's text can be (256 KB), with colours on every line: one layout of it must not stall the view.
    #[test]
    fn laying_out_the_largest_text_takes_a_fraction_of_a_second() {
        let text: String =
            (0..4500).map(|n| format!("\u{1b}[32mcore:\u{1b}[0m line {n:05} abcdefghijklmnopqrstuvwxyz\n")).collect();
        let started = std::time::Instant::now();
        let rows = layout(&text, 86, 34);

        assert!(rows.len() >= 4500);
        // Generous: a debug build on a loaded machine; a release build takes a tenth of it.
        assert!(started.elapsed() < std::time::Duration::from_secs(3), "{:?}", started.elapsed());
    }
}
