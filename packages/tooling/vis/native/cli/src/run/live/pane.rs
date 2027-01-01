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

use super::flex::Cache;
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

/// What the glyph nodes of the bar remember of their layouts (their text and their layout cache, by position). They are the nodes
/// React keeps when the bar gets shorter or its thumb moves, and a node that was not changed answers a layout call from what it
/// measured before, which is how a bar keeps the size of a longer one. Memory, not state: two panes are equal whatever they remember.
#[derive(Clone, Debug, Default)]
pub(super) struct Carried(pub(super) Vec<(&'static str, Cache)>);

impl PartialEq for Carried {
    fn eq(&self, _: &Carried) -> bool {
        true
    }
}

impl Eq for Carried {}

/// A `ScrollView` of the component library and the `ControlledScrollView` inside it, as React runs them: what they keep in
/// refs (which the callbacks read and write at once) and in state (which the next render draws with, so it lags by a commit).
///
/// A commit is: render with the states, lay the tree out, run the layout effects of the components that rendered (the items
/// measure themselves and queue the content's new height; the content effect calls `onContentHeightChange` for the height that
/// was rendered; the viewport effect measures the window), apply what was queued, and draw again if a state changed. The offset the
/// content is moved up by, the bar and its thumb are all drawn from the states, which is why a frame can show a window that the
/// refs have already left. **Only a component whose state changed renders again** (or one whose parent did): a scroll view that
/// nothing touched is not measured again, however the layout around it changed, until the app renders (a key, a tick, a
/// resize) and every scroll view with it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) struct Pane {
    /// The refs of the scroll view: the offset (`getScrollOffset`), the height of its content and of its window.
    pub(super) offset: usize,
    pub(super) content: usize,
    pub(super) viewport: usize,
    /// The states it was last rendered with: the offset the content is moved up by, and the content and window heights that
    /// decide the bar.
    pub(super) drawn_offset: usize,
    pub(super) drawn_content: usize,
    pub(super) drawn_viewport: usize,
    /// The controlled view's own: the size of its window it last saw (the ref `V()` and the state that was rendered), the heights of
    /// its items by key, their sum as a ref and as the state that was rendered, the content height it last reported, and the width
    /// its items last measured themselves at (the dependency of their effect).
    q_ref: (usize, usize),
    q_state: (usize, usize),
    items: Vec<(String, usize)>,
    total_ref: usize,
    total_state: usize,
    reported: usize,
    ran_width: Option<usize>,
    /// Whether the last tree had the bar's wrapper around the window (`None` before the first one).
    pub(super) wrapped: Option<bool>,
    /// What the glyphs of the bar took from the layout call before, and what the next call takes (the tree that is painted is the
    /// one of the last call, so it takes what that one took).
    pub(super) carried_last: Carried,
    pub(super) carried_next: Carried,
    queued: Queued,
    /// What renders in the next commit: the scroll view (a state of its own changed), the controlled view alone, and whether the
    /// scroll view's parent did (its children are new elements, so the items measure themselves again).
    sv_dirty: bool,
    ctl_dirty: bool,
    parent: bool,
}

/// What has been queued for the next render.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct Queued {
    offset: Option<usize>,
    content: Option<usize>,
    viewport: Option<usize>,
    total: Option<usize>,
    q: Option<(usize, usize)>,
}

impl Pane {
    /// `getBottomOffset`: how far the content can scroll.
    pub(super) fn bottom(&self) -> usize {
        self.content.saturating_sub(self.viewport)
    }

    /// The setter of the offset (`e`): the ref changes at once, the state is queued.
    fn set_offset(&mut self, offset: usize) {
        if offset != self.offset {
            self.offset = offset;
            self.queued.offset = Some(offset);
        }
    }

    /// `scrollBy`: clamped to the content.
    pub(super) fn scroll_by(&mut self, rows: i64) {
        let target = (self.offset as i64 + rows).clamp(0, self.bottom() as i64) as usize;

        self.set_offset(target);
    }

    /// `scrollTo`.
    pub(super) fn scroll_to(&mut self, offset: usize) {
        self.set_offset(offset.min(self.bottom()));
    }

    pub(super) fn scroll_to_bottom(&mut self) {
        self.scroll_to(self.bottom());
    }

    pub(super) fn scroll_to_top(&mut self) {
        self.scroll_to(0);
    }

    /// A layout call is over: the glyphs of the bar keep what they measured for the next one, which starts from what they had.
    pub(super) fn carry(&mut self, glyphs: Carried) {
        self.carried_last = std::mem::replace(&mut self.carried_next, glyphs);
    }

    /// The app rendered: this scroll view and everything in it does too.
    pub(super) fn app_rendered(&mut self) {
        self.sv_dirty = true;
        self.parent = true;
    }

    /// The window is mounted anew inside the scroll view (the bar's wrapper came or went): its own refs and states start over,
    /// the scroll view's stay.
    pub(super) fn remount(&mut self) {
        self.carried_last = Carried::default();
        self.carried_next = Carried::default();
        self.q_ref = (0, 0);
        self.q_state = (0, 0);
        self.items.clear();
        self.total_ref = 0;
        self.total_state = 0;
        self.reported = 0;
        self.ran_width = None;
    }

    /// What the controlled view does while it renders: the heights it has are carried to the items it is given now (by key; a new
    /// one is 0), and when their sum is not the sum it had, the state takes it at once (a state set while rendering).
    pub(super) fn render(&mut self, keys: &[String]) {
        if !(self.sv_dirty || self.ctl_dirty || self.parent) {
            return;
        }

        // The same key at the same place is the usual case (a lookup by position first keeps this linear).
        self.items = keys
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let height = match self.items.get(index) {
                    Some((old, height)) if old == key => *height,
                    _ => self.items.iter().find(|(old, _)| old == key).map_or(0, |(_, height)| *height),
                };

                (key.clone(), height)
            })
            .collect();

        let total: usize = self.items.iter().map(|(_, height)| *height).sum();

        if total != self.total_ref {
            self.total_ref = total;
            self.total_state = total;
        }
    }

    /// `onContentHeightChange` of the scroll view: it follows to the new bottom when following, when the window was within
    /// three rows of the old bottom and the content grew; otherwise it only keeps the window inside the content.
    fn content_changed(&mut self, new: usize, previous: usize, follow: bool) {
        let near = self.offset as i64 >= self.bottom() as i64 - FOLLOW_THRESHOLD;

        self.content = new;
        self.queued.content = Some(new);

        let target = self.bottom();

        if (follow && near && new > previous) || self.offset > target {
            self.set_offset(target);
        }
    }

    /// The layout effects of one commit, for the sizes the layout gave: the window's and the items' heights. Only what rendered
    /// runs its effects. Applies what was queued; whether a component has to render in the next commit.
    pub(super) fn commit(&mut self, window: (usize, usize), heights: &[usize], follow: bool) -> bool {
        if !(self.sv_dirty || self.ctl_dirty || self.parent) {
            return false;
        }

        // The items measure themselves first (children before parents), when their effect's dependencies changed: their element
        // (the parent rendered) or the width the window had.
        if self.parent || self.ran_width != Some(self.q_state.0) {
            self.ran_width = Some(self.q_state.0);

            for (index, &height) in heights.iter().enumerate() {
                if self.items.get(index).is_some_and(|(_, old)| *old != height) {
                    self.items[index].1 = height;

                    let total: usize = self.items.iter().map(|(_, height)| *height).sum();

                    if total != self.total_ref {
                        self.total_ref = total;
                        self.queued.total = Some(total);
                    }
                }
            }
        }

        // The content effect reports the height that was rendered.
        if self.total_state != self.reported {
            let previous = self.reported;

            self.reported = self.total_state;
            self.content_changed(self.total_state, previous, follow);
        }

        // The viewport effect measures the window.
        if window != self.q_ref {
            self.q_ref = window;
            self.viewport = window.1;
            self.queued.viewport = Some(window.1);
            self.queued.q = Some(window);
        }

        self.parent = false;

        self.flush()
    }

    /// The queued states become the rendered ones: the components whose state changed render in the next commit. Whether any does.
    pub(super) fn flush(&mut self) -> bool {
        let queued = std::mem::take(&mut self.queued);

        self.sv_dirty = false;
        self.ctl_dirty = false;

        if let Some(value) = queued.offset {
            self.sv_dirty |= value != self.drawn_offset;
            self.drawn_offset = value;
        }

        if let Some(value) = queued.content {
            self.sv_dirty |= value != self.drawn_content;
            self.drawn_content = value;
        }

        if let Some(value) = queued.viewport {
            self.sv_dirty |= value != self.drawn_viewport;
            self.drawn_viewport = value;
        }

        if let Some(value) = queued.total {
            self.ctl_dirty |= value != self.total_state;
            self.total_state = value;
        }

        if let Some(value) = queued.q {
            self.ctl_dirty |= value != self.q_state;
            self.q_state = value;
        }

        self.sv_dirty || self.ctl_dirty
    }

    /// Whether the tree has the bar: the content is taller than a window that has a height (states, as drawn).
    pub(super) fn has_bar(&self) -> bool {
        self.drawn_viewport > 0 && self.drawn_content > self.drawn_viewport
    }
}

/// A stretch of one row with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Run {
    pub(super) text: String,
    pub(super) width: u16,
    pub(super) style: Style,
}

/// Merges the cells of a row into runs of one style.
pub(super) fn runs(row: &[rich::Cell]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();

    for cell in row {
        match runs.last_mut() {
            Some(last) if last.style == cell.style => {
                last.text.push_str(&cell.text);
                last.width += cell.width;
            }
            _ => runs.push(Run { text: cell.text.clone(), width: cell.width, style: cell.style }),
        }
    }

    runs
}
