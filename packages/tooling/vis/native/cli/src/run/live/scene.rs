//! The screen as a tree of boxes, built the way Node's `VisTaskRunnerApp` builds it, laid out by [`flex`] and painted in tree
//! order: what Node's renderer does, so that everything that depends on the size of the terminal, on how the layout engine shrinks a box
//! or on how a scroll view measures itself falls out of the tree and is not a rule of its own.
//!
//! What is here: the three layouts of the app (the list alone, the list beside the output panel, the output panel alone;
//! the list and the panel are side by side from 100 columns and stacked below), the task list panel (header, scroll view of
//! rows, panel of the running slots, filter bar), and the root's footer and output panel as boxes of the sizes they have
//! (their insides are drawn by `draw::footer` and `outpanel::draw` at the rectangle the tree gives them).
//!
//! **The scroll view feeds back.** `ScrollView` of the component library reads its own size after it was laid out (the height
//! of its window, and the height of every item) and draws again with what it found: a scrollbar when the content is taller
//! than the window, and its content moved up by `marginTop: -offset`. Both change the box's size in the *next* layout, which is
//! why the stacked layout settles on other sizes than its first pass gives (the content of a window scrolled to the bottom is
//! as tall as the window, the bar is as tall as the window...). [`settle`] draws again until the sizes stay, as React does
//! between two frames, and applies the scroll view's own rules (`pane.rs`) to what it measured.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use super::draw;
use super::flex::Memory;
use super::flex::{self, Align, Dim, Direction, Id, Justify, Mode, Tree, UNDEFINED};
use super::outpanel;
use super::pane::{Focus, Pane, View};
use super::rich;
use super::state::{Phase, State};
use crate::run::duration::format_ms;

/// What a node paints of its own, in the order the renderer does: the border, then the text.
#[derive(Clone)]
enum Paint {
    /// A single-line border on the sides that are set (left, top, right, bottom).
    Border([bool; 4], Style),
    /// Text on the node's box, wrapped to its width.
    Text(String, Style),
    /// The rows of a task's output, each with its own styled runs, from the top of the node.
    Rows(Rc<Wrapped>),
    /// The footer, drawn by `draw::footer` at the top of the node.
    Footer,
    /// The output panel, drawn by `outpanel::draw` in the node's rectangle (with the focus when set).
    Output(bool),
    /// A dialog's frame: the background and the rounded border.
    Dialog,
    /// The rows of a text on a dialog's background.
    RowsOnPopup(Rc<Wrapped>),
    /// The rows of a dialog's footer: a row after the first has the dim of the whole text and no bold of its own.
    FooterRows(Rc<Wrapped>),
}

#[derive(Default, Clone)]
struct Entry {
    paints: Vec<Paint>,
    /// `overflow: hidden`: the children are clipped to the box inside its border.
    clip: bool,
}

/// The scroll view's pieces that are measured after a layout: the box of its window and the boxes of its items.
#[derive(Clone, Default)]
struct Sv {
    window: Option<Id>,
    items: Vec<Id>,
}

/// What the app shows in the output panel's place, which decides the panel's tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// No task: a box with two lines.
    Empty,
    /// A task that has printed nothing yet.
    Waiting,
    /// The task's text in a scroll view.
    Text,
}

/// A frame's tree, laid out, with what the painting and the feedback need to find in it.
pub(super) struct Scene {
    tree: Tree,
    entries: HashMap<Id, Entry>,
    root: Id,
    list: Sv,
    output: Sv,
    /// The help popup's own tree (over everything; the quit dialog is drawn under it). Its `list` is the popup's scroll view.
    popup: Option<Box<Scene>>,
    /// The quit dialog's (under the help popup). Its `list` is its scroll view.
    quit: Option<Box<Scene>>,
    /// What the nodes of this tree remember after its layout, for the next one.
    memory: Memory,
}

/// The text of the output panel as the tree measures it: wrapped rows by width.
pub(super) struct Wrapped {
    empty: bool,
    /// The text has a control character (the escape of a style code).
    escaped: bool,
    /// A hash of the text: two texts that hash alike measure alike.
    key: u64,
    parsed: Vec<rich::Line>,
    cache: RefCell<HashMap<usize, Rc<Vec<rich::Line>>>>,
    measures: RefCell<HashMap<usize, Rc<Vec<rich::Line>>>>,
}

impl Wrapped {
    pub(super) fn new(text: &str) -> Wrapped {
        let clean = rich::sanitize(text);

        Wrapped {
            empty: text.is_empty(),
            escaped: rich::controls(&clean),
            key: text_key(text),
            parsed: rich::parse_clean(&clean),
            cache: RefCell::new(HashMap::new()),
            measures: RefCell::new(HashMap::new()),
        }
    }

    /// The rows the layout measures the text as (which are not always the rows that are drawn: `rich::wrap_measured`).
    pub(super) fn measure_rows(&self, width: usize) -> Rc<Vec<rich::Line>> {
        if self.empty {
            return Rc::new(Vec::new());
        }

        if let Some(rows) = self.measures.borrow().get(&width) {
            return rows.clone();
        }

        let rows = Rc::new(rich::wrap_measured(&self.parsed, width));
        let mut cache = self.measures.borrow_mut();

        if cache.len() >= 3 {
            cache.clear();
        }

        cache.insert(width, rows.clone());

        rows
    }

    pub(super) fn rows(&self, width: usize) -> Rc<Vec<rich::Line>> {
        // No output is no text at all (not one empty row): the window is empty and has nothing to scroll.
        if self.empty {
            return Rc::new(Vec::new());
        }

        if let Some(rows) = self.cache.borrow().get(&width) {
            return rows.clone();
        }

        let rows = Rc::new(rich::wrap(&self.parsed, width, self.escaped));
        let mut cache = self.cache.borrow_mut();

        // A window dragged across many widths asks for many wraps of a text that can be a quarter of a megabyte: keep the latest few.
        if cache.len() >= 3 {
            cache.clear();
        }

        cache.insert(width, rows.clone());

        rows
    }
}

/// A hash of a text, which a leaf that measures it is known by.
fn text_key(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();

    text.hash(&mut hasher);

    hasher.finish()
}

fn flex_style(f: impl FnOnce(&mut flex::Style)) -> flex::Style {
    let mut style = flex::Style::default();

    f(&mut style);

    style
}

/// The width Node lays a text out at (`getStringWidth`): an em dash, `█`, `•` and the other ambiguous characters are two wide
/// there and drawn in one cell.
fn laid_out_width(text: &str) -> f32 {
    text.chars().map(|character| f32::from(super::nodewidth::layout_width(character))).sum()
}

/// `measureTextNode`: a text as wide as it is when it fits, else wrapped to the whole columns there are.
fn measure_text(text: &str, width: f32, mode: Mode) -> (f32, f32) {
    let widest = text.lines().map(laid_out_width).fold(0.0_f32, f32::max);
    let lines = text.split('\n').count().max(1) as f32;
    let natural = if text.contains('\n') { widest } else { laid_out_width(text) };

    if mode == Mode::Undefined || width.is_nan() || natural <= width {
        return (natural, lines);
    }

    // Wrapping into no room leaves the text as it is.
    if width <= 0.0 {
        return (natural, lines);
    }

    let room = if width < 1.0 { 1 } else { width.floor() as usize };
    let rows = rich::wrap_plain(text, room);

    (rows.iter().map(|row| laid_out_width(row)).fold(0.0, f32::max), rows.len() as f32)
}

struct Builder {
    tree: Tree,
    entries: HashMap<Id, Entry>,
}

impl Builder {
    fn node(&mut self, style: flex::Style, children: &[Id]) -> Id {
        self.tree.add(style, children)
    }

    fn text(&mut self, text: &str, style: Style) -> Id {
        let owned = text.to_owned();
        let measured = owned.clone();
        let id = self
            .tree
            .leaf(flex::Style::default(), Box::new(move |width, mode, _, _| measure_text(&measured, width, mode)));

        self.tree.keyed(id, text_key(text));

        self.entries.entry(id).or_default().paints.push(Paint::Text(owned, style));

        id
    }

    fn paint(&mut self, id: Id, paint: Paint) {
        self.entries.entry(id).or_default().paints.push(paint);
    }

    fn clip(&mut self, id: Id) {
        self.entries.entry(id).or_default().clip = true;
    }
}

const GRAY: Color = Color::Indexed(8);

fn plain() -> Style {
    Style::new()
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// The inputs of a frame that are not the state's own: the size, the lines of the footer and the text the panel measures.
struct Inputs<'a> {
    state: &'a State,
    columns: u16,
    rows: u16,
    footer_lines: usize,
    kind: Kind,
    wrapped: Option<Rc<Wrapped>>,
    last: bool,
}

/// One task's row (`TaskListRow`): the mark, the icon in a box of 6, the id and its pin label in a box that grows, and, in the full
/// list, the cache label and the duration in boxes of 8 and 12 that end the row.
fn task_row(b: &mut Builder, state: &State, index: usize, active: bool, compact: bool) -> Id {
    let row = &state.rows[index];
    let (icon, icon_style) = match row.phase {
        Phase::Pending => ("  \u{b7}  ".to_owned(), Style::new().fg(GRAY).add_modifier(Modifier::BOLD)),
        // A long-lived task that is up is a service that is up: a green dot where the others spin.
        Phase::Running if row.persistent => {
            ("  \u{25cf}  ".to_owned(), Style::new().fg(Color::Green).add_modifier(Modifier::BOLD))
        }
        Phase::Running => (
            format!("  {}  ", draw::SPINNER[state.frame % draw::SPINNER.len()]),
            Style::new().fg(Color::Gray).add_modifier(Modifier::BOLD),
        ),
        Phase::Success | Phase::Hit => {
            ("  \u{2713}  ".to_owned(), Style::new().fg(Color::Green).add_modifier(Modifier::BOLD))
        }
        Phase::Failure => ("  \u{2716}  ".to_owned(), Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)),
        Phase::Skipped => ("  \u{2014}  ".to_owned(), Style::new().fg(GRAY).add_modifier(Modifier::BOLD)),
    };
    let mark = b.text(if active { ">" } else { " " }, plain());
    let icon_text = b.text(&icon, icon_style);
    let icon_box = b.node(flex_style(|s| s.width = Dim::Points(f32::from(draw::ICON_BOX))), &[icon_text]);
    let id_style = if active { bold().add_modifier(Modifier::REVERSED) } else { plain() };
    let mut name = vec![b.text(&row.id, id_style)];
    let pin = if state.pins[0] == Some(index) {
        Some(" [1]")
    } else if state.pins[1] == Some(index) {
        Some(" [2]")
    } else {
        None
    };

    if let Some(label) = pin {
        name.push(b.text(label, draw::dim()));
    }

    let name_box = b.node(flex_style(|s| s.grow = 1.0), &name);
    let mut children = vec![mark, icon_box, name_box];

    if !compact {
        let (cache, cache_style) = match row.phase {
            Phase::Pending | Phase::Running => ("\u{2026}", draw::dim()),
            Phase::Hit => ("Local", plain()),
            Phase::Success | Phase::Failure | Phase::Skipped => ("\u{2014}", draw::dim()),
        };
        let (duration, duration_style) = match row.phase {
            Phase::Pending => ("\u{2026}".to_owned(), draw::dim()),
            Phase::Running if row.persistent => {
                ("running".to_owned(), Style::new().fg(Color::Green).add_modifier(Modifier::DIM))
            }
            Phase::Running => (format_ms(row.elapsed_ms), plain()),
            _ => (row.duration_ms.map_or_else(|| "\u{2014}".to_owned(), format_ms), plain()),
        };
        let cache_text = b.text(cache, cache_style);
        let cache_box = b.node(
            flex_style(|s| {
                s.width = Dim::Points(8.0);
                s.justify = Justify::End;
            }),
            &[cache_text],
        );
        let duration_text = b.text(&duration, duration_style);
        let duration_box = b.node(
            flex_style(|s| {
                s.width = Dim::Points(f32::from(draw::DURATION_BOX));
                s.justify = Justify::End;
            }),
            &[duration_text],
        );

        children.push(cache_box);
        children.push(duration_box);
    }

    b.node(flex_style(|_| {}), &children)
}

/// `ScrollView` of the component library around `content`: the window, the content moved up by the offset, and a bar when the
/// content is taller than a window that has a height. `outer` is the style it was given.
fn scroll_view(b: &mut Builder, outer: flex::Style, pane: &Pane, items: &[Id], bar_style: Style) -> (Id, Sv) {
    let wrapped: Vec<Id> = items
        .iter()
        .map(|&item| {
            b.node(
                flex_style(|s| {
                    s.direction = Direction::Column;
                    s.shrink = 0.0;
                    s.width = Dim::Percent(100.0);
                }),
                &[item],
            )
        })
        .collect();
    let content = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.width = Dim::Percent(100.0);
            s.margin = [0.0, -(pane.drawn_offset as f32), 0.0, 0.0];
        }),
        &wrapped,
    );
    let hidden = b.node(flex_style(|s| s.width = Dim::Percent(100.0)), &[content]);

    b.clip(hidden);

    let window = b.node(flex_style(|s| s.width = Dim::Percent(100.0)), &[hidden]);
    let mut controlled_style = outer;

    controlled_style.grow = 1.0;

    let controlled = b.node(controlled_style, &[window]);
    let sv = Sv { window: Some(window), items: wrapped };

    if pane.has_bar() {
        let glyphs = outpanel::bar(pane.drawn_viewport, pane.drawn_content, pane.drawn_offset);
        let leaves: Vec<Id> = glyphs.iter().map(|glyph| b.text(glyph, bar_style)).collect();
        let bar = b.node(
            flex_style(|s| {
                s.direction = Direction::Column;
                s.shrink = 0.0;
                s.width = Dim::Points(1.0);
            }),
            &leaves,
        );
        let wrapper = b.node(
            flex_style(|s| {
                s.grow = outer.grow;
                s.shrink = outer.shrink;
            }),
            &[controlled, bar],
        );

        b.clip(wrapper);

        return (wrapper, sv);
    }

    (controlled, sv)
}

/// `TaskListPanel`: a bordered column of the header, the scroll view of the rows, the slots' panel and the filter bar.
fn list_panel(b: &mut Builder, input: &Inputs, compact: bool, focused: bool) -> (Id, Sv) {
    let state = input.state;
    let visible = state.visible();
    let selected = visible.get(state.selected).copied();
    let border_style = Style::new().fg(draw::border_colour(state, focused));

    // The header: the badge, the title and, in the full list, the two column titles.
    let badge = b.text(" VIS ", bold().add_modifier(Modifier::REVERSED));
    let title = b.text(&format!(" {}", state.title()), plain());
    let mut header_kids = vec![badge, title];

    if !compact {
        let cache = b.text("Cache", draw::dim());
        let cache_box = b.node(
            flex_style(|s| {
                s.width = Dim::Points(8.0);
                s.justify = Justify::End;
            }),
            &[cache],
        );
        let duration = b.text("Duration", draw::dim());
        let duration_box = b.node(
            flex_style(|s| {
                s.width = Dim::Points(f32::from(draw::DURATION_BOX));
                s.justify = Justify::End;
            }),
            &[duration],
        );
        let columns = b.node(
            flex_style(|s| {
                s.grow = 1.0;
                s.justify = Justify::End;
            }),
            &[cache_box, duration_box],
        );

        header_kids.push(columns);
    }

    let header = b.node(
        flex_style(|s| {
            s.shrink = 0.0;
            s.padding = [1.0, 0.0, 1.0, 0.0];
        }),
        &header_kids,
    );
    let items: Vec<Id> =
        visible.iter().map(|&index| task_row(b, state, index, focused && Some(index) == selected, compact)).collect();
    let empty = Pane::default();
    let pane = state.list.as_ref().unwrap_or(&empty);
    let (sv, handles) = scroll_view(
        b,
        flex_style(|s| {
            s.grow = 1.0;
            s.shrink = 1.0;
            s.padding = [1.0, 1.0, 1.0, 1.0];
        }),
        pane,
        &items,
        Style::new().fg(GRAY),
    );
    let mut children = vec![header, sv];

    // The slots' panel: a rule on top, the running tasks and a waiting row for each slot nothing fills.
    let running: Vec<usize> =
        visible.iter().copied().filter(|&index| state.rows[index].phase == Phase::Running).collect();
    let pending = visible.iter().filter(|&&index| state.rows[index].phase == Phase::Pending).count();
    let slots = state.settings.slots.min(running.len() + pending);

    if slots > 1 {
        let rows: Vec<Id> = (0..slots)
            .map(|slot| match running.get(slot) {
                Some(&index) => task_row(b, state, index, focused && Some(index) == selected, compact),
                None => {
                    let space = b.text(" ", plain());
                    let dot = b.text("  \u{b7}  ", Style::new().fg(GRAY).add_modifier(Modifier::BOLD));
                    let dot_box = b.node(flex_style(|s| s.width = Dim::Points(f32::from(draw::ICON_BOX))), &[dot]);
                    let waiting = b.text("Waiting for task...", draw::dim());

                    b.node(flex_style(|_| {}), &[space, dot_box, waiting])
                }
            })
            .collect();
        let panel = b.node(
            flex_style(|s| {
                s.direction = Direction::Column;
                s.shrink = 0.0;
                s.border = [0.0, 1.0, 0.0, 0.0];
                s.padding = [1.0, 1.0, 1.0, 1.0];
            }),
            &rows,
        );

        b.paint(panel, Paint::Border([false, true, false, false], Style::new().fg(GRAY)));
        children.push(panel);
    }

    // The filter bar: a rule, then the prompt, the text and a cursor.
    if state.filter_active {
        let prompt = b.text("/ ", Style::new().fg(Color::Gray).add_modifier(Modifier::BOLD));
        let shown = rich::plain_text(&state.filter_text);
        let text = b.text(&shown, plain());
        let cursor = b.text(" ", Style::new().add_modifier(Modifier::REVERSED));
        let bar = b.node(
            flex_style(|s| {
                s.shrink = 0.0;
                s.border = [0.0, 1.0, 0.0, 0.0];
                s.padding = [1.0, 0.0, 1.0, 0.0];
            }),
            &[prompt, text, cursor],
        );

        b.paint(bar, Paint::Border([false, true, false, false], Style::new().fg(GRAY)));
        children.push(bar);
    }

    let panel = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.grow = 1.0;
            s.border = [1.0, 1.0, 1.0, 1.0];
        }),
        &children,
    );

    b.paint(panel, Paint::Border([true, true, true, true], border_style));

    (panel, handles)
}

/// `OutputPanel`'s box and what is in it, of the size it takes in the layout.
fn output_panel(b: &mut Builder, input: &Inputs) -> (Id, Sv, Option<Id>) {
    let empty = Pane::default();
    let pane = input.state.pane.as_ref().unwrap_or(&empty);
    let border = [1.0, 1.0, 1.0, 1.0];

    match input.kind {
        Kind::Empty => {
            let first = b.text("Select a task to view output", draw::dim());
            let second = b.text("Press Enter or 1/2 to pin", draw::dim());
            let id = b.node(
                flex_style(|s| {
                    s.direction = Direction::Column;
                    s.grow = 1.0;
                    s.border = border;
                    s.padding = [2.0, 1.0, 2.0, 1.0];
                    s.align = Align::Center;
                    s.justify = Justify::Center;
                }),
                &[first, second],
            );

            (id, Sv::default(), None)
        }
        Kind::Waiting => {
            let waiting = b.text("Waiting for task output\u{2026}", draw::dim());
            let inner = b.node(
                flex_style(|s| {
                    s.grow = 1.0;
                    s.align = Align::Center;
                    s.justify = Justify::Center;
                }),
                &[waiting],
            );
            let id = b.node(
                flex_style(|s| {
                    s.direction = Direction::Column;
                    s.grow = 1.0;
                    s.border = border;
                    s.padding = [2.0, 1.0, 2.0, 1.0];
                }),
                &[inner],
            );

            (id, Sv::default(), None)
        }
        Kind::Text => {
            let wrapped = input.wrapped.clone().expect("a text to measure");
            let painted = wrapped.clone();
            let key = wrapped.key;
            let text = b.tree.leaf(
                flex_style(|_| {}),
                Box::new(move |width, mode, _, _| {
                    let room = if mode == Mode::Undefined || width.is_nan() {
                        1_000_000
                    } else {
                        width.max(0.0).floor() as usize
                    };
                    let rows = wrapped.measure_rows(room);
                    let widest = rows
                        .iter()
                        .map(|row| row.iter().map(|cell| usize::from(cell.width)).sum::<usize>())
                        .max()
                        .unwrap_or(0);

                    (widest as f32, rows.len() as f32)
                }),
            );
            b.tree.keyed(text, key);
            b.paint(text, Paint::Rows(painted));

            let (sv, handles) = scroll_view(
                b,
                flex_style(|s| {
                    s.grow = 1.0;
                    s.padding = [2.0, 0.0, 2.0, 0.0];
                }),
                pane,
                &[text],
                Style::new().fg(GRAY),
            );
            let wrap = b.node(
                flex_style(|s| {
                    s.grow = 1.0;
                    s.shrink = 1.0;
                    s.padding = [0.0, 1.0, 0.0, 1.0];
                }),
                &[sv],
            );
            let mut inside = vec![wrap];

            // The input mode's banner: one row (or more where it wraps) under the text, inside the border, that does not shrink.
            if input.state.interactive.is_some() {
                let words =
                    b.text("INTERACTIVE | keystrokes forwarded to task | Esc to exit", bold().fg(Color::Yellow));

                inside.push(b.node(
                    flex_style(|s| {
                        s.shrink = 0.0;
                        s.justify = Justify::Center;
                        s.padding = [1.0, 0.0, 1.0, 0.0];
                    }),
                    &[words],
                ));
            }

            let id = b.node(
                flex_style(|s| {
                    s.direction = Direction::Column;
                    s.grow = 1.0;
                    s.border = border;
                }),
                &inside,
            );

            (id, handles, Some(text))
        }
    }
}

/// The whole app for a terminal of `columns` x `rows`: the layouts of `VisTaskRunnerApp` and the footer's room.
fn assemble(input: &Inputs) -> Scene {
    let state = input.state;
    let (columns, rows) = (input.columns, input.rows);
    let mut b = Builder { tree: Tree::new(), entries: HashMap::new() };
    let footer = b.node(
        flex_style(|s| {
            s.shrink = 0.0;
            s.height = Dim::Points((1 + draw::footer_height(input.footer_lines)) as f32);
        }),
        &[],
    );

    b.paint(footer, Paint::Footer);

    let mut list = Sv::default();
    let mut output = Sv::default();
    let body = match state.view {
        View::List => {
            let (panel, handles) = list_panel(&mut b, input, false, true);

            list = handles;

            vec![b.node(flex_style(|s| s.grow = 1.0), &[panel])]
        }
        View::Fullscreen => {
            let (panel, handles, _) = output_panel(&mut b, input);

            b.paint(panel, Paint::Output(true));
            output = handles;

            vec![b.node(flex_style(|s| s.grow = 1.0), &[panel])]
        }
        View::Split => {
            let (panel, list_handles) = list_panel(&mut b, input, true, state.focus == Focus::Tasks);
            let (out, out_handles, _) = output_panel(&mut b, input);

            b.paint(out, Paint::Output(state.focus == Focus::Output));
            list = list_handles;
            output = out_handles;

            if columns >= draw::SPLIT_MIN_COLUMNS {
                let left = b.node(flex_style(|s| s.width = Dim::Points((f32::from(columns) * 0.4).floor())), &[panel]);
                let right = b.node(flex_style(|s| s.grow = 1.0), &[out]);

                vec![b.node(
                    flex_style(|s| {
                        s.grow = 1.0;
                    }),
                    &[left, right],
                )]
            } else {
                let top = b.node(flex_style(|s| s.height = Dim::Points((f32::from(rows) * 0.45).floor())), &[panel]);
                let bottom = b.node(flex_style(|s| s.grow = 1.0), &[out]);

                vec![top, bottom]
            }
        }
    };
    let mut kids = body;

    kids.push(footer);

    let app = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.width = Dim::Points(f32::from(columns));
            s.height = Dim::Points(f32::from(rows));
        }),
        &kids,
    );
    let root = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.shrink = 0.0;
            s.width = Dim::Points(f32::from(columns));
        }),
        &[app],
    );
    let Builder { mut tree, entries, .. } = b;

    tree.recall(root, input.state.layouts.app.memory(input.last));
    tree.calculate(root, UNDEFINED, UNDEFINED);

    let memory = tree.remember(root);

    Scene { tree, entries, root, list, output, popup: None, quit: None, memory }
}

/// The kind of output panel the state has.
fn kind_of(state: &State) -> Kind {
    match state.output_row() {
        None => Kind::Empty,
        Some(row) => {
            if state.text(row).is_empty() && matches!(state.rows[row].phase, Phase::Pending | Phase::Running) {
                Kind::Waiting
            } else {
                Kind::Text
            }
        }
    }
}

/// The text of the output panel for `state`, parsed once per change.
fn wrapped_of(state: &State) -> Option<Rc<Wrapped>> {
    if state.view == View::List || kind_of(state) != Kind::Text {
        return None;
    }

    let row = state.output_row()?;
    let version = state.version(row);

    if let Some((cached_row, cached_version, wrapped)) = &*state.wrapped.borrow() {
        if *cached_row == row && *cached_version == version {
            return Some(wrapped.clone());
        }
    }

    let wrapped = Rc::new(Wrapped::new(state.text(row)));

    *state.wrapped.borrow_mut() = Some((row, version, wrapped.clone()));

    Some(wrapped)
}

/// The frame's tree for `state` at this size, as the panes are now: the layout call that was the last one.
pub(super) fn build(state: &State, columns: u16, rows: u16, seconds: Option<u64>) -> Scene {
    build_call(state, columns, rows, true, seconds)
}

/// One layout call. `last` is the tree that was laid out last (what is painted), and the one after it is the next: they differ in what
/// the bars' glyph nodes took from the call before.
fn build_call(state: &State, columns: u16, rows: u16, last: bool, seconds: Option<u64>) -> Scene {
    let (_, _, lines) = draw::footer_parts(state, columns);
    let kind = kind_of(state);
    let wrapped = wrapped_of(state);

    let mut scene = assemble(&Inputs { state, columns, rows, footer_lines: lines.len(), kind, wrapped, last });

    if let Some(seconds) = seconds {
        let empty = Pane::default();

        scene.quit = Some(Box::new(quit_dialog(
            state.quit_view.as_ref().unwrap_or(&empty),
            seconds,
            columns,
            rows,
            state.layouts.quit.memory(last),
        )));
    }

    if let Some(pane) = &state.help {
        scene.popup = Some(Box::new(help_dialog(pane, columns, rows, state.layouts.help.memory(last))));
    }

    scene
}

/// The background of the popups (`#1e1e1e`).
const POPUP_BACKGROUND: Color = Color::Rgb(30, 30, 30);

/// A text on a dialog's background, styled by the SGR codes in it as Node's `Text` draws it.
fn popup_text(b: &mut Builder, text: &str) -> Id {
    let id = styled_text(b, text);

    if let Some(entry) = b.entries.get_mut(&id) {
        for paint in &mut entry.paints {
            if let Paint::Rows(rows) = paint {
                *paint = Paint::RowsOnPopup(Rc::clone(rows));
            }
        }
    }

    id
}

/// A text of the help as a leaf: the pieces are styled as Node's `Text` draws them (`bold` `white`, `dimColor`).
fn help_text(b: &mut Builder, pieces: &[draw::Piece]) -> Id {
    let text: String = pieces
        .iter()
        .map(|(text, look)| match look {
            draw::Look::Key => format!("\u{1b}[1m\u{1b}[37m{text}\u{1b}[22m\u{1b}[39m"),
            draw::Look::Label => format!("\u{1b}[2m{text}\u{1b}[22m"),
        })
        .collect();

    popup_text(b, &text)
}

/// One section of the help (`<Box flexDirection="column" marginBottom={1}>`): the rule and the name in a row, then the lines.
fn help_section(b: &mut Builder, section: &draw::HelpSection, last: bool) -> Id {
    let rule = help_text(b, &[("\u{2500}\u{2500} ", draw::Look::Label)]);
    let name = help_text(b, &[(section.name, draw::Look::Key)]);
    let mut heading = vec![rule, name];

    if let Some(note) = section.note {
        heading.push(help_text(b, &[(note, draw::Look::Label)]));
    }

    let mut children = vec![b.node(flex_style(|s| s.margin = [0.0, 0.0, 0.0, 1.0]), &heading)];

    for row in &section.rows {
        children.push(match row {
            draw::HelpRow::Pair(first, second) => {
                let first = help_text(b, first);
                let cell = b.node(flex_style(|s| s.width = Dim::Points(draw::CELL)), &[first]);
                let second = help_text(b, second);

                b.node(flex::Style::default(), &[cell, second])
            }
            draw::HelpRow::Single(pieces) => help_text(b, pieces),
        });
    }

    b.node(
        flex_style(|s| {
            s.direction = Direction::Column;

            if !last {
                s.margin = [0.0, 0.0, 0.0, 1.0];
            }
        }),
        &children,
    )
}

/// How a dialog's items are built.
type Items = Box<dyn Fn(&mut Builder) -> Vec<Id>>;

/// What a dialog of the component library is made of, apart from its size: the title, the width it asks for, the items of its scroll
/// view and the footer (a text with SGR codes).
struct DialogSpec {
    title: String,
    title_style: Style,
    width: u16,
    items: Items,
    footer: String,
    scrollbar: Style,
}

/// `Dialog` of the component library: a box centred on the screen with a border, a title, the scroll view of the content
/// (`flexGrow 1`, `flexShrink 1`) and the footer. `cap` is its `maxHeight` (four fifths of the terminal), which the layout has no
/// notion of: a dialog that came out taller is laid out again with that height.
fn dialog_tree(
    pane: &Pane,
    columns: u16,
    rows: u16,
    cap: Option<f32>,
    memory: &Memory,
    spec: &DialogSpec,
) -> (Scene, Id) {
    let mut b = Builder { tree: Tree::new(), entries: HashMap::new() };
    let title_text = b.text(&spec.title, spec.title_style);
    let title_gap = b.node(flex_style(|s| s.margin = [0.0, 0.0, 0.0, 1.0]), &[title_text]);
    let title = b.node(
        flex_style(|s| {
            s.shrink = 0.0;
            s.padding = [2.0, 0.0, 2.0, 0.0];
        }),
        &[title_gap],
    );
    let items = (spec.items)(&mut b);
    let (text, handles) = scroll_view(
        &mut b,
        flex_style(|s| {
            s.grow = 1.0;
            s.shrink = 1.0;
            s.padding = [2.0, 0.0, 2.0, 0.0];
        }),
        pane,
        &items,
        spec.scrollbar,
    );
    let words = popup_text(&mut b, &spec.footer);

    // The bold of a key is not turned off again before the text after it (the renderer writes `ESC[22m` and the dim goes on), so the
    // text between the keys is bold on the row a key is on; a row it wraps onto starts with the dim of the whole text alone.
    if let Some(entry) = b.entries.get_mut(&words) {
        for paint in &mut entry.paints {
            if let Paint::RowsOnPopup(rows) = paint {
                *paint = Paint::FooterRows(Rc::clone(rows));
            }
        }
    }
    let footer = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.align = Align::Center;
            s.shrink = 0.0;
            s.margin = [0.0, 1.0, 0.0, 0.0];
            s.padding = [2.0, 0.0, 2.0, 0.0];
        }),
        &[words],
    );
    let dialog = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.border = [1.0; 4];
            s.padding = [0.0, 1.0, 0.0, 1.0];
            s.width = Dim::Points(f32::from(spec.width.min(columns.saturating_sub(4))));

            if let Some(height) = cap {
                s.height = Dim::Points(height);
            }
        }),
        &[title, text, footer],
    );

    b.paint(dialog, Paint::Dialog);

    let root = b.node(
        flex_style(|s| {
            s.align = Align::Center;
            s.justify = Justify::Center;
            s.width = Dim::Points(f32::from(columns));
            s.height = Dim::Points(f32::from(rows));
        }),
        &[dialog],
    );
    let Builder { mut tree, entries } = b;

    tree.recall(root, memory);
    tree.calculate(root, UNDEFINED, UNDEFINED);

    let remembered = tree.remember(root);

    (
        Scene {
            tree,
            entries,
            root,
            list: handles,
            output: Sv::default(),
            popup: None,
            quit: None,
            memory: remembered,
        },
        dialog,
    )
}

/// A dialog's tree for a terminal of this size, its scroll view as `pane` has it.
fn dialog(pane: &Pane, columns: u16, rows: u16, memory: &Memory, spec: &DialogSpec) -> Scene {
    let (scene, dialog) = dialog_tree(pane, columns, rows, None, memory, spec);
    let limit = (f32::from(rows) * 0.8).floor();

    if scene.tree.layout(dialog).height > limit {
        return dialog_tree(pane, columns, rows, Some(limit), memory, spec).0;
    }

    scene
}

/// A key of a footer (bold, white, inside the dim text) and the text around the keys (bold after a key, as captured), in the SGR codes `popup_text` reads.
fn key(text: &str) -> String {
    format!("\u{1b}[1m\u{1b}[2m\u{1b}[37m{text}\u{1b}[39m\u{1b}[22m")
}

fn footer_text(text: &str) -> String {
    format!("\u{1b}[1m\u{1b}[2m{text}\u{1b}[22m")
}

/// The help popup (`vis-task-runner-app.tsx`).
fn help_dialog(pane: &Pane, columns: u16, rows: u16, memory: &Memory) -> Scene {
    let base = Style::new().bg(POPUP_BACKGROUND);
    let spec = DialogSpec {
        title: "KEYBOARD SHORTCUTS".to_owned(),
        title_style: base.fg(Color::Cyan).add_modifier(Modifier::BOLD),
        width: draw::HELP_WIDTH,
        items: Box::new(|b| {
            let model = draw::help_model();

            model.iter().enumerate().map(|(at, section)| help_section(b, section, at + 1 == model.len())).collect()
        }),
        // Node measures the two arrows as four columns, so the text is placed as if it were 23 wide and drawn 21.
        footer: format!(
            "{}{}{}{}{}{}",
            key("\u{2191}\u{2193}"),
            footer_text(" scroll "),
            key("?"),
            footer_text("/"),
            key("Esc"),
            footer_text(" close")
        ),
        scrollbar: base.fg(Color::Cyan),
    };

    dialog(pane, columns, rows, memory, &spec)
}

/// The quit dialog (`quit-dialog.tsx`): `Exiting in N…`, a line of text and the hint to quit or stay.
fn quit_dialog(pane: &Pane, seconds: u64, columns: u16, rows: u16, memory: &Memory) -> Scene {
    let base = Style::new().bg(POPUP_BACKGROUND);
    let spec = DialogSpec {
        title: format!("Exiting in {seconds}\u{2026}"),
        title_style: base.fg(Color::Cyan).add_modifier(Modifier::BOLD),
        width: draw::DIALOG_WIDTH,
        items: Box::new(|b| vec![popup_text(b, "\u{1b}[2mStay to explore the results interactively.\u{1b}[22m")]),
        footer: format!(
            "\u{1b}[2mPress \u{1b}[22m{}{}{}{}",
            key("q"),
            footer_text(" to exit, "),
            key("any key"),
            footer_text(" to stay")
        ),
        scrollbar: base.fg(Color::Cyan),
    };

    dialog(pane, columns, rows, memory, &spec)
}

impl Scene {
    fn height(&self, id: Id) -> usize {
        self.tree.layout(id).height.max(0.0) as usize
    }

    /// The width and the height of a box as it was laid out (the window is measured in both).
    fn size(&self, id: Id) -> (usize, usize) {
        let layout = self.tree.layout(id);

        (layout.width.max(0.0) as usize, layout.height.max(0.0) as usize)
    }

    /// The absolute rectangle of a node.
    fn rect(&self, target: Id) -> Option<Rect> {
        fn find(scene: &Scene, id: Id, x: i32, y: i32, target: Id) -> Option<(i32, i32)> {
            let layout = scene.tree.layout(id);
            let (x, y) = (x + layout.left as i32, y + layout.top as i32);

            if id == target {
                return Some((x, y));
            }

            scene.tree.children(id).iter().find_map(|&child| find(scene, child, x, y, target))
        }

        let (x, y) = find(self, self.root, 0, 0, target)?;
        let layout = self.tree.layout(target);

        Some(Rect::new(x.max(0) as u16, y.max(0) as u16, layout.width.max(0.0) as u16, layout.height.max(0.0) as u16))
    }
}

/// Mounts and unmounts the scroll views the state needs, and tells them what they render: the structure of the tree (whether the
/// bar's wrapper is there, which mounts the window anew) and the items.
fn prepare_panes(state: &mut State, columns: u16, app_rendered: bool) {
    // The side by side and the stacked layouts are different elements: when a resize crosses the switch, both panels are mounted
    // anew (their scroll views start from the top with nothing measured, and the output follows to the bottom as on any first
    // measurement).
    let stacked = (state.view == View::Split).then_some(columns < draw::SPLIT_MIN_COLUMNS);

    if stacked.is_some() && state.stacked.is_some() && state.stacked != stacked {
        state.pane = None;
        state.list = None;

        // The dialogs sit at another place in the root's children: they are mounted anew as well (the popup at its top, the
        // countdown from its start).
        state.help = state.help.take().map(|_| Pane::default());
        state.quit = state.quit.map(|_| std::time::Instant::now());
        state.quit_view = None;
    }

    state.stacked = stacked;

    if state.view == View::Fullscreen {
        state.list = None;
    } else {
        let keys: Vec<String> = state.visible().into_iter().map(|index| state.rows[index].id.clone()).collect();
        let fresh = state.list.is_none();
        let pane = state.list.get_or_insert_with(Pane::default);

        if app_rendered || fresh {
            pane.app_rendered();
        }

        remount_if_restructured(pane);
        pane.render(&keys);
    }

    // The quit dialog renders again when its number changes.
    let seconds = state.seconds_left(std::time::Instant::now());

    if seconds.is_some() {
        let changed = seconds != state.quit_shown;
        let fresh = state.quit_view.is_none();
        let pane = state.quit_view.get_or_insert_with(Pane::default);

        if app_rendered || fresh || changed {
            pane.app_rendered();
        }

        remount_if_restructured(pane);
        pane.render(&["0".to_owned()]);
    } else {
        state.quit_view = None;
    }

    state.quit_shown = seconds;

    if let Some(pane) = state.help.as_mut() {
        let fresh = pane.wrapped.is_none();

        if app_rendered || fresh {
            pane.app_rendered();
        }

        remount_if_restructured(pane);
        pane.render(&(0..draw::help_model().len()).map(|item| item.to_string()).collect::<Vec<_>>());
    }

    if state.view != View::List && kind_of(state) == Kind::Text {
        let fresh = state.pane.is_none();
        let pane = state.pane.get_or_insert_with(Pane::default);

        if app_rendered || fresh {
            pane.app_rendered();
        }

        remount_if_restructured(pane);
        pane.render(&["0".to_owned()]);
    } else {
        state.pane = None;
    }
}

/// The window's own component is mounted anew when the tree around it changes shape (the bar's wrapper): decided when the scroll
/// view renders.
fn remount_if_restructured(pane: &mut Pane) {
    let bar = pane.has_bar();

    if pane.wrapped.is_some_and(|before| before != bar) {
        pane.remount();
    }

    pane.wrapped = Some(bar);
}

/// The layout effects of a commit: every scroll view measures its window and its items in the tree just laid out. Whether any
/// state changed.
fn commit(state: &mut State, scene: &Scene) -> bool {
    let mut changed = false;
    let follow = state.auto_scroll;

    // What every tree remembers of this layout call is what the next one starts from.
    state.layouts.app.carry(scene.memory.clone());

    match scene.popup.as_deref() {
        Some(popup) => state.layouts.help.carry(popup.memory.clone()),
        None => state.layouts.help.forget(),
    }

    match scene.quit.as_deref() {
        Some(popup) => state.layouts.quit.carry(popup.memory.clone()),
        None => state.layouts.quit.forget(),
    }

    if let (Some(pane), Some(window)) = (state.list.as_mut(), scene.list.window) {
        let heights: Vec<usize> = scene.list.items.iter().map(|&item| scene.height(item)).collect();

        changed |= pane.commit(scene.size(window), &heights, false);
    }

    if let (Some(pane), Some(window)) = (state.pane.as_mut(), scene.output.window) {
        let heights: Vec<usize> = scene.output.items.iter().map(|&item| scene.height(item)).collect();

        changed |= pane.commit(scene.size(window), &heights, follow);
    }

    for (pane, popup) in
        [(state.help.as_mut(), scene.popup.as_deref()), (state.quit_view.as_mut(), scene.quit.as_deref())]
    {
        if let (Some(pane), Some(popup)) = (pane, popup) {
            if let Some(window) = popup.list.window {
                let heights: Vec<usize> = popup.list.items.iter().map(|&item| popup.height(item)).collect();

                changed |= pane.commit(popup.size(window), &heights, false);
            }
        }
    }

    changed
}

/// Draws the screen again, commit after commit, as React does until no state changes: the scroll views measure what was laid out
/// and queue what they saw. `state`'s panes end up as Node's would be; the returned scene is the last tree laid out (and drawn).
pub(super) fn settle(state: &mut State, columns: u16, rows: u16) -> Scene {
    // The first commit is the app's own render when something happened (a key, a tick, a resize); after it only what changed renders.
    let mut app_rendered = std::mem::take(&mut state.app_render);

    for _ in 0..60 {
        prepare_panes(state, columns, app_rendered);
        app_rendered = false;

        let scene = build_call(state, columns, rows, false, state.seconds_left(std::time::Instant::now()));

        if commit(state, &scene) {
            continue;
        }

        // The calls the app made with a timer after it changed the view run once the frame has settled, and so do the keys' scrolls.
        if state.apply_restores() {
            continue;
        }

        return scene;
    }

    debug_assert!(false, "the scroll views did not settle in 60 commits at {columns}x{rows}");

    prepare_panes(state, columns, false);

    build_call(state, columns, rows, false, state.seconds_left(std::time::Instant::now()))
}

/// Writes `text` at (`x`, `y`) inside `clip`: what falls outside is cut, a wide character is whole or absent.
fn write(buffer: &mut Buffer, clip: Rect, x: i32, y: i32, text: &str, style: Style) {
    let area = buffer.area;
    let top = i32::from(clip.y).max(i32::from(area.y));
    let bottom = (i32::from(clip.y) + i32::from(clip.height)).min(i32::from(area.y) + i32::from(area.height));

    if y < top || y >= bottom {
        return;
    }

    let left = i32::from(clip.x).max(i32::from(area.x));
    let right = (i32::from(clip.x) + i32::from(clip.width)).min(i32::from(area.x) + i32::from(area.width));

    // Text that starts inside the clip is written whole (the buffer keeps a cluster of characters together and cuts at the room
    // there is); only what starts outside it, to the left, is cut a character at a time.
    if x >= left {
        if x < right {
            buffer.set_stringn(x as u16, y as u16, text, (right - x) as usize, Style::reset().patch(style));
        }

        return;
    }

    let mut column = x;

    for character in text.chars() {
        let symbol = character.to_string();
        let width = i32::from(draw::cell_width(&symbol));

        if width == 0 {
            continue;
        }

        if column >= left && column + width <= right {
            buffer.set_stringn(column as u16, y as u16, &symbol, width as usize, Style::reset().patch(style));
        }

        column += width;
    }
}

/// `limited` says that a box with `overflow: hidden` is around: the renderer then leaves out a node that lies entirely outside the
/// clip, with everything in it. A box without height at the top of the window is such a node, and what overflows it is not drawn.
fn paint_node(
    scene: &Scene,
    state: &State,
    id: Id,
    origin: (i32, i32),
    (clip, limited): (Rect, bool),
    buffer: &mut Buffer,
) {
    let layout = scene.tree.layout(id);
    let (x, y) = (origin.0 + layout.left as i32, origin.1 + layout.top as i32);
    let (width, height) = (layout.width as i32, layout.height as i32);

    if limited
        && (x + width <= i32::from(clip.x)
            || x >= i32::from(clip.x) + i32::from(clip.width)
            || y + height <= i32::from(clip.y)
            || y >= i32::from(clip.y) + i32::from(clip.height))
    {
        return;
    }

    let entry = scene.entries.get(&id).cloned().unwrap_or_default();

    for paint in &entry.paints {
        match paint {
            Paint::Border(edges, style) => {
                let [left, top, right, bottom] = *edges;
                let inner = (width - i32::from(left) - i32::from(right)).max(0) as usize;
                let line = |first: &str, middle: &str, last: &str| {
                    format!(
                        "{}{}{}",
                        if left { first } else { "" },
                        middle.repeat(inner),
                        if right { last } else { "" }
                    )
                };

                if top {
                    write(buffer, clip, x, y, &line("\u{250c}", "\u{2500}", "\u{2510}"), *style);
                }

                if bottom && height > 0 {
                    write(buffer, clip, x, y + height - 1, &line("\u{2514}", "\u{2500}", "\u{2518}"), *style);
                }

                let first = y + i32::from(top);
                let last = y + height - i32::from(bottom);

                for row in first..last {
                    if left {
                        write(buffer, clip, x, row, "\u{2502}", *style);
                    }

                    if right {
                        write(buffer, clip, x + width - 1, row, "\u{2502}", *style);
                    }
                }
            }
            Paint::Text(text, style) => {
                let natural = text.lines().map(laid_out_width).fold(0.0_f32, f32::max);
                let lines: Vec<String> = if natural > layout.width && layout.width > 0.0 {
                    rich::wrap_plain(text, layout.width as usize)
                } else {
                    text.split('\n').map(str::to_owned).collect()
                };

                for (row, line) in lines.iter().enumerate() {
                    write(buffer, clip, x, y + row as i32, line, *style);
                }
            }
            Paint::Rows(wrapped) | Paint::RowsOnPopup(wrapped) | Paint::FooterRows(wrapped) => {
                let background =
                    matches!(paint, Paint::RowsOnPopup(_) | Paint::FooterRows(_)).then_some(POPUP_BACKGROUND);
                let footer = matches!(paint, Paint::FooterRows(_));
                let rows = wrapped.rows(layout.width.max(0.0) as usize);
                // Only the rows inside the clip are made into runs: the text can be a quarter of a megabyte.
                let first = (i32::from(clip.y) - y).max(0) as usize;
                let last = ((i32::from(clip.y) + i32::from(clip.height) - y).max(0) as usize).min(rows.len());

                for (row, line) in rows.iter().enumerate().take(last).skip(first) {
                    let mut column = x;

                    for run in super::pane::runs(line) {
                        let mut style = background.map_or(run.style, |color| run.style.bg(color));

                        if footer && row > 0 && style.fg.is_none() && style.add_modifier.contains(Modifier::DIM) {
                            style = style.remove_modifier(Modifier::BOLD);
                        }

                        write(buffer, clip, column, y + row as i32, &run.text, style);
                        column += i32::from(run.width);
                    }
                }
            }
            Paint::Footer => {
                let top = y.max(0) as u16;

                draw::paint_footer(state, top, buffer);
            }
            Paint::Output(focused) => {
                if let Some(rect) = scene.rect(id) {
                    outpanel::draw(state, rect, *focused, buffer);
                }
            }
            Paint::Dialog => {
                draw::dialog_frame(buffer, x.max(0) as u16, y.max(0) as u16, width.max(0) as u16, height.max(0) as u16);
            }
        }
    }

    let mut inner = clip;

    if entry.clip {
        let (left, top) = (x, y);
        let right = x + width;
        let bottom = y + height;
        let x1 = left.max(i32::from(clip.x));
        let y1 = top.max(i32::from(clip.y));
        let x2 = right.min(i32::from(clip.x) + i32::from(clip.width));
        let y2 = bottom.min(i32::from(clip.y) + i32::from(clip.height));

        inner = Rect::new(x1.max(0) as u16, y1.max(0) as u16, (x2 - x1).max(0) as u16, (y2 - y1).max(0) as u16);
    }

    for &child in scene.tree.children(id) {
        paint_node(scene, state, child, (x, y), (inner, limited || entry.clip), buffer);
    }
}

// ------------------------------------------------------------------------------------ the blocks of the exit summary

/// A styled text as a leaf: its width and height under the constraints are those of the rows `rich` wraps it into, as
/// `measureTextNode` gives them.
fn styled_text(b: &mut Builder, text: &str) -> Id {
    let wrapped = Rc::new(Wrapped::new(text));
    let measured = Rc::clone(&wrapped);
    let row_width = |row: &rich::Line| row.iter().map(|cell| f32::from(cell.layout)).sum::<f32>();
    let id = b.tree.leaf(
        flex::Style::default(),
        Box::new(move |width, mode, _, _| {
            let natural_rows = measured.measure_rows(usize::MAX / 4);
            let natural = natural_rows.iter().map(&row_width).fold(0.0_f32, f32::max);
            let lines = natural_rows.len() as f32;

            if measured.empty {
                return (0.0, 0.0);
            }

            if mode == Mode::Undefined || width.is_nan() || natural <= width || width <= 0.0 {
                return (natural, lines);
            }

            let rows = measured.measure_rows(width.floor().max(1.0) as usize);

            (rows.iter().map(&row_width).fold(0.0, f32::max), rows.len() as f32)
        }),
    );

    b.tree.keyed(id, wrapped.key);
    b.entries.entry(id).or_default().paints.push(Paint::Rows(wrapped));

    id
}

/// What the block of `Header` and its body look like when the terminal has `width` columns (`CommandSummary`: a row of a badge, a
/// bullet and the title with a gap of one, then a column of texts that starts a row lower and three cells in), as the rows of text
/// that Node's renderer writes: every style as the SGR codes it opens and closes, and a line break after each row.
///
/// `body` holds the texts (each with its own SGR sequences); a text with nothing in it is no row at all.
pub(super) fn summary_block(width: u16, bullet: Color, title: &str, body: &[String]) -> String {
    let mut b = Builder { tree: Tree::new(), entries: HashMap::new() };
    let gap = |b: &mut Builder| {
        b.node(
            flex_style(|s| {
                s.width = Dim::Points(1.0);
                s.shrink = 0.0;
            }),
            &[],
        )
    };
    let badge = b.text(" VIS ", bold().add_modifier(Modifier::REVERSED));
    let dot = b.text("\u{2022}", bold().fg(bullet));
    let title = b.text(title, plain());
    let (first, second) = (gap(&mut b), gap(&mut b));
    let head = b.node(flex_style(|_| {}), &[badge, first, dot, second, title]);
    let texts: Vec<Id> = body.iter().map(|text| styled_text(&mut b, text)).collect();
    let column = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.margin = [0.0, 1.0, 0.0, 0.0];
            s.padding = [3.0, 0.0, 0.0, 0.0];
        }),
        &texts,
    );
    let root = b.node(
        flex_style(|s| {
            s.direction = Direction::Column;
            s.shrink = 0.0;
        }),
        &[head, column],
    );

    b.tree.calculate(root, f32::from(width), UNDEFINED);

    let height = b.tree.layout(root).height.max(0.0) as u16;
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));

    paint_static(&b.tree, &b.entries, root, (0, 0), &mut buffer);

    sgr_rows(&buffer)
}

/// Paints the texts of a tree of [`summary_block`] in tree order.
fn paint_static(tree: &Tree, entries: &HashMap<Id, Entry>, id: Id, origin: (i32, i32), buffer: &mut Buffer) {
    let layout = tree.layout(id);
    let (x, y) = (origin.0 + layout.left as i32, origin.1 + layout.top as i32);
    let clip = buffer.area;

    for paint in entries.get(&id).map(|entry| entry.paints.as_slice()).unwrap_or_default() {
        match paint {
            Paint::Text(text, style) => {
                let natural = text.lines().map(laid_out_width).fold(0.0_f32, f32::max);
                let lines: Vec<String> = if natural > layout.width && layout.width > 0.0 {
                    rich::wrap_plain(text, layout.width as usize)
                } else {
                    text.split('\n').map(str::to_owned).collect()
                };

                for (row, line) in lines.iter().enumerate() {
                    write(buffer, clip, x, y + row as i32, line, *style);
                }
            }
            Paint::Rows(wrapped) => {
                for (row, line) in wrapped.rows(layout.width.max(0.0) as usize).iter().enumerate() {
                    let mut column = x;

                    for run in super::pane::runs(line) {
                        write(buffer, clip, column, y + row as i32, &run.text, run.style);
                        column += i32::from(run.width);
                    }
                }
            }
            _ => {}
        }
    }

    for &child in tree.children(id) {
        paint_static(tree, entries, child, (x, y), buffer);
    }
}

/// The SGR codes a style opens and closes, in the order the renderer writes them: bold, dim, reverse, then the colour.
fn sgr_codes(style: Style) -> Vec<(String, String)> {
    let mut codes = Vec::new();
    let modifiers = style.add_modifier;

    if modifiers.contains(Modifier::BOLD) {
        codes.push(("1".to_owned(), "22".to_owned()));
    }

    if modifiers.contains(Modifier::DIM) {
        codes.push(("2".to_owned(), "22".to_owned()));
    }

    if modifiers.contains(Modifier::REVERSED) {
        codes.push(("7".to_owned(), "27".to_owned()));
    }

    match style.fg {
        Some(Color::Red) => codes.push(("31".to_owned(), "39".to_owned())),
        Some(Color::Green) => codes.push(("32".to_owned(), "39".to_owned())),
        Some(Color::Yellow) => codes.push(("33".to_owned(), "39".to_owned())),
        _ => {}
    }

    codes
}

/// The rows of a painted buffer as text with SGR sequences: a style is opened when a cell needs it and closed when the next one does
/// not (what it keeps open stays open), every row closes what is open at its end and drops the plain spaces it ends with.
fn sgr_rows(buffer: &Buffer) -> String {
    let mut out = String::new();

    for y in 0..buffer.area.height {
        let mut cells: Vec<(String, Vec<(String, String)>)> = Vec::new();

        for x in 0..buffer.area.width {
            let cell = &buffer[(x, y)];

            if cell.symbol().is_empty() {
                continue;
            }

            cells.push((cell.symbol().to_owned(), sgr_codes(Style::new().fg(cell.fg).add_modifier(cell.modifier))));
        }

        while cells.last().is_some_and(|(symbol, codes)| symbol == " " && codes.is_empty()) {
            cells.pop();
        }

        let mut open: Vec<(String, String)> = Vec::new();

        for (symbol, codes) in &cells {
            for code in open.iter().filter(|code| !codes.contains(code)) {
                out.push_str(&format!("\u{1b}[{}m", code.1));
            }

            for code in codes.iter().filter(|code| !open.contains(code)) {
                out.push_str(&format!("\u{1b}[{}m", code.0));
            }

            open = codes.clone();
            out.push_str(symbol);
        }

        for code in &open {
            out.push_str(&format!("\u{1b}[{}m", code.1));
        }

        out.push('\n');
    }

    out
}

/// Paints the scene into the buffer in tree order.
pub(super) fn paint(scene: &Scene, state: &State, buffer: &mut Buffer) {
    let clip = buffer.area;

    paint_node(scene, state, scene.root, (0, 0), (clip, false), buffer);
}

/// Paints the dialogs over what is there: the quit dialog, and the help popup over it.
pub(super) fn paint_popups(scene: &Scene, state: &State, buffer: &mut Buffer) {
    // Node builds the quit dialog before the help popup and paints in that order, so when both are open the popup is on top.
    for popup in [&scene.quit, &scene.popup].into_iter().flatten() {
        paint_node(popup, state, popup.root, (0, 0), (buffer.area, false), buffer);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::time::Instant;

    use super::*;
    use crate::run::live::state::{Row, Settings};

    pub(in crate::run::live) fn running_state(ids: &[&str], running: &[usize]) -> State {
        let rows = ids.iter().map(|id| Row::pending(id)).collect();
        let mut state = State::new(
            "target build for 4 projects".to_owned(),
            rows,
            Settings { slots: 3, auto_exit_seconds: 0 },
            Instant::now(),
        );

        state.start_tasks(running, Instant::now());

        state
    }

    /// The rows of the frame as text, after the panes have settled.
    pub(in crate::run::live) fn frame_text(state: &mut State, columns: u16, rows: u16) -> Vec<String> {
        settle(state, columns, rows);

        let area = Rect::new(0, 0, columns, rows);
        let mut buffer = Buffer::empty(area);

        draw::render(state, None, area, &mut buffer);

        (0..rows)
            .map(|y| (0..columns).map(|x| buffer[(x, y)].symbol().to_owned()).collect::<String>().trim_end().to_owned())
            .collect()
    }

    /// A state as the oracle's configuration describes it.
    pub(in crate::run::live) fn state_of(cfg: &serde_json::Value) -> State {
        let ids: Vec<&str> = cfg["ids"].as_array().expect("ids").iter().map(|id| id.as_str().expect("id")).collect();
        let slots = cfg["slots"].as_u64().unwrap_or(3) as usize;
        let rows = ids.iter().map(|id| Row::pending(id)).collect();
        let mut state = State::new(
            format!("target build for {} projects", ids.len()),
            rows,
            Settings { slots, auto_exit_seconds: 0 },
            Instant::now(),
        );
        let running: Vec<usize> = cfg["running"]
            .as_array()
            .map_or_else(Vec::new, |list| list.iter().map(|index| index.as_u64().expect("index") as usize).collect());

        state.start_tasks(&running, Instant::now());

        for done in cfg["done"].as_array().into_iter().flatten() {
            let index = done["idx"].as_u64().expect("idx") as usize;
            let phase = if done["status"] == "failure" { Phase::Failure } else { Phase::Success };

            state.end_task(index, phase, done["duration"].as_u64().unwrap_or(5));
        }

        if cfg["allDone"] == true {
            state.done = true;
            state.end_ms = 0;
        }

        for (id, text) in cfg["outputs"].as_object().into_iter().flatten() {
            let row = ids.iter().position(|candidate| candidate == id).expect("a task");

            state.set_output(row, text.as_str().expect("text").to_owned());
        }

        state.view = match cfg["view"].as_str() {
            Some("split") => View::Split,
            Some("fullscreen") => View::Fullscreen,
            _ => View::List,
        };
        state.focus = if cfg["focus"] == "output" { Focus::Output } else { Focus::Tasks };
        state.selected = cfg["selected"].as_u64().unwrap_or(0) as usize;

        if cfg["filterActive"] == true {
            state.filter_active = true;
        }

        if let Some(text) = cfg["filterText"].as_str() {
            state.filter_text = text.to_owned();
        }

        state.status = match cfg["statusFilter"].as_str() {
            Some("failed") => crate::run::live::state::Status::Failed,
            Some("running") => crate::run::live::state::Status::Running,
            Some("passed") => crate::run::live::state::Status::Passed,
            _ => crate::run::live::state::Status::All,
        };

        if let Some(pins) = cfg["pins"].as_array() {
            for (slot, id) in pins.iter().enumerate() {
                if let Some(id) = id.as_str() {
                    state.pins[slot] = ids.iter().position(|candidate| *candidate == id);
                }
            }
        }

        state
    }

    /// Frames of Node's own app (the oracle: `tests/run_tui/corpus/app-frames.mjs.in`) against the tree here, text only.
    #[test]
    fn the_frames_equal_the_ones_node_draws() {
        // `APP_FRAMES=<file>` runs the whole grid (`ALL=1` of `app-frames.mjs.in`) instead of the committed sample.
        let text = match std::env::var("APP_FRAMES") {
            Ok(path) => std::fs::read_to_string(path).expect("the frames"),
            Err(_) => include_str!("../../../tests/fixtures/app_frames_corpus.json").to_owned(),
        };
        let cases: Vec<serde_json::Value> = serde_json::from_str(&text).expect("the frames");
        let mut wrong: Vec<(usize, String)> = Vec::new();

        assert!(cases.len() >= 100, "the corpus is the oracle: {} frames", cases.len());

        let mut by_view: std::collections::BTreeMap<String, (usize, usize)> = std::collections::BTreeMap::new();

        for case in &cases {
            let cfg = &case["cfg"];
            let (columns, rows) = (cfg["columns"].as_u64().unwrap() as u16, cfg["rows"].as_u64().unwrap() as u16);
            let mut state = state_of(cfg);
            let want: Vec<String> =
                case["rows"].as_array().unwrap().iter().map(|row| row.as_str().unwrap().to_owned()).collect();
            let got = if draw::is_too_small(columns, rows) { vec![] } else { frame_text(&mut state, columns, rows) };
            let key = format!(
                "{}{}{}",
                cfg["view"].as_str().unwrap_or("list"),
                if cfg["view"] == "split" {
                    format!("/{}", cfg["focus"].as_str().unwrap_or(""))
                } else {
                    String::new()
                },
                if cfg["allDone"] == true { " done" } else { " running" }
            );
            let entry = by_view.entry(key).or_default();

            entry.0 += 1;

            if got.is_empty() && draw::is_too_small(columns, rows) {
                continue;
            }

            let trim =
                |rows: Vec<String>| -> Vec<String> { rows.into_iter().map(|row| row.trim_end().to_owned()).collect() };
            let (got, want) = (trim(got), trim(want));
            let mut got_trimmed = got.clone();

            while got_trimmed.last().is_some_and(String::is_empty) {
                got_trimmed.pop();
            }

            let mut want_trimmed = want.clone();

            while want_trimmed.last().is_some_and(String::is_empty) {
                want_trimmed.pop();
            }

            if got_trimmed != want_trimmed {
                entry.1 += 1;

                let diff: Vec<String> = (0..want_trimmed.len().max(got_trimmed.len()))
                    .filter(|&row| want_trimmed.get(row) != got_trimmed.get(row))
                    .take(4)
                    .map(|row| {
                        format!(
                            "  row {row}\n    node: {:?}\n    here: {:?}",
                            want_trimmed.get(row).map_or("", String::as_str),
                            got_trimmed.get(row).map_or("", String::as_str)
                        )
                    })
                    .collect();

                wrong.push((
                    usize::from(columns) * usize::from(rows),
                    format!(
                        "{columns}x{rows} {} {} ids={} outputs={:?}\n{}",
                        cfg["view"],
                        cfg["focus"],
                        cfg["ids"].as_array().map_or(0, Vec::len),
                        cfg["outputs"]
                            .as_object()
                            .map(|o| o.values().map(|v| v.as_str().unwrap_or("").lines().count()).collect::<Vec<_>>()),
                        diff.join("\n")
                    ),
                ));
            }
        }

        wrong.sort_by_key(|(size, _)| *size);

        let mut report = String::new();

        for (key, (total, failed)) in &by_view {
            report.push_str(&format!("{key}: {failed} of {total} differ\n"));
        }

        for (_, text) in wrong.iter().take(std::env::var("SHOW").ok().and_then(|n| n.parse().ok()).unwrap_or(2)) {
            report.push_str(text);
            report.push('\n');
        }

        eprintln!("FRAMES\n{report}");
        assert!(wrong.is_empty(), "{} of {} frames differ", wrong.len(), cases.len());
    }
}

#[cfg(test)]
mod layout_tests {
    use super::tests::{frame_text, running_state};
    use super::*;

    #[test]
    fn a_popup_shrunk_to_a_window_of_two_rows_squeezes_its_first_heading_out_of_it() {
        // Captured against Node (`help-short-cached`): at 13 rows the window is two rows, the first section's heading box is laid out
        // with no height, and the renderer leaves out a box outside the window's clip with what overflows it.
        let mut state = running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[]);

        state.help = Some(Pane::default());

        let at_14 = {
            state.app_render = true;
            frame_text(&mut state, 80, 14)
        };

        assert!(at_14[6].contains("NAVIGATION"), "{at_14:?}");

        state.app_render = true;

        let at_13 = frame_text(&mut state, 80, 13);

        assert!(at_13.iter().all(|row| !row.contains("NAVIGATION")), "{at_13:?}");
        assert!(
            at_13[6].contains("\u{2588}\u{2502}") && at_13[7].contains("\u{2591}\u{2502}"),
            "the bar has the window's two rows: {at_13:?}"
        );
    }

    #[test]
    fn a_popup_scrolled_to_its_end_keeps_the_small_window_it_has_when_the_terminal_grows() {
        // Captured against Node (`help-scroll-resize-cached`): scrolled to the end at 16 rows, the content is moved up until the
        // window shows the last four rows, and a layout that is as tall as what is left of the content keeps that window.
        let mut state = running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[]);

        state.help = Some(Pane::default());
        frame_text(&mut state, 80, 16);
        state.scroll_help(crate::run::live::state::Scroll::Bottom);

        let at_16 = frame_text(&mut state, 80, 16);

        assert!(at_16[9].contains("? Toggle help"), "{at_16:?}");

        state.app_render = true;

        let at_24 = frame_text(&mut state, 80, 24);
        assert!(at_24.iter().any(|row| row.contains("? Toggle help")), "{at_24:?}");
        assert!(
            at_24[6].contains('\u{256d}') && at_24[17].contains('\u{256f}'),
            "the popup is twelve rows, as it was at 16: {at_24:?}"
        );
    }

    fn long_output(lines: usize) -> String {
        (0..lines).map(|n| format!("line {n}\n")).collect::<String>().trim_end().to_owned()
    }

    /// The stacked layout of Node at 80x24 with a long output (probed in Node: the list is 7 rows, the panel 12, the footer 5): the
    /// list box shrinks against the panel because the panel's content, moved up by its offset, is as tall as its window.
    #[test]
    fn the_stacked_layout_shrinks_the_list_against_the_panel() {
        let mut state = running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

        state.set_output(0, long_output(100));
        state.view = View::Split;
        state.focus = Focus::Output;

        let rows = frame_text(&mut state, 80, 24);

        assert!(rows[6].starts_with('\u{2514}'), "the list ends on row 6: {}", rows[6]);
        assert!(rows[7].starts_with("\u{250f} \u{2022} app:build"), "the panel starts on row 7: {}", rows[7]);
        assert!(rows[18].starts_with('\u{2517}'), "and ends on row 18: {}", rows[18]);
        assert!(rows[19].starts_with('\u{2500}'), "the footer's rule is on row 19: {}", rows[19]);
        assert!(rows[10].contains("line 88"), "following: the window is at the bottom: {}", rows[10]);
    }

    /// The same run at 120x40 has the panel beside the list; crossing the 100-column switch mounts both again, so the output follows
    /// to the bottom (finding 8: "resizing jumps to the bottom").
    #[test]
    fn crossing_the_switch_mounts_the_panels_anew() {
        let mut state = running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

        state.set_output(0, long_output(100));
        state.view = View::Split;
        state.focus = Focus::Output;
        frame_text(&mut state, 120, 40);
        state.pane.as_mut().expect("mounted").scroll_to_top();
        state.app_render = true;

        let top = frame_text(&mut state, 120, 40);

        assert!(top.iter().any(|row| row.contains("line 0")), "scrolled to the top first");

        state.app_render = true;

        let stacked = frame_text(&mut state, 80, 30);

        // The window follows to the bottom as the panel mounts and ends near it (the layout moved the list under it meanwhile).
        assert!(
            stacked.iter().any(|row| row.contains("line 93")),
            "the output follows to its bottom:\n{}",
            stacked.join("\n")
        );
        assert!(!stacked.iter().any(|row| row.contains("line 0 ")));
    }

    /// Whatever the size, every row of the frame is as wide as the terminal and the footer is on the last rows.
    #[test]
    fn every_size_from_the_minimum_up_is_laid_out_inside_the_terminal() {
        for columns in [40, 41, 43, 57, 79, 99, 100, 101] {
            for rows in [10, 11, 14, 19, 33] {
                for view in [View::List, View::Split, View::Fullscreen] {
                    let mut state =
                        running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

                    state.set_output(0, long_output(30));
                    state.view = view;

                    let frame = frame_text(&mut state, columns, rows);

                    assert_eq!(frame.len(), usize::from(rows));
                    assert!(frame.iter().all(|row| row.chars().count() <= usize::from(columns)));
                }
            }
        }
    }

    /// Node's timer that puts the window back runs once; a task that had printed nothing had no scroll view for it to find, so the
    /// output that comes later opens at the bottom, following.
    #[test]
    fn a_timer_that_found_no_scroll_view_does_not_wait_for_one() {
        use crate::tty::{Key, Name};

        let mut state = running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

        state.press_all(&[Key::named(Name::Return)], std::time::Instant::now());
        frame_text(&mut state, 120, 40);
        assert!(state.pane.is_none(), "a task with no output shows a message");

        state.set_output(0, long_output(100));
        frame_text(&mut state, 120, 40);

        let pane = state.pane.as_ref().expect("mounted");

        assert!(pane.offset > 0 && pane.offset == pane.bottom(), "{pane:?}");
    }

    /// The notice replaces the whole app: the panels are unmounted and come back mounted anew.
    #[test]
    fn the_panels_are_mounted_anew_after_the_terminal_was_below_the_minimum() {
        let mut state = running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

        state.set_output(0, long_output(100));
        state.view = View::Split;
        state.focus = Focus::Output;
        frame_text(&mut state, 120, 40);
        state.pane.as_mut().expect("mounted").scroll_to_top();
        state.app_render = true;
        frame_text(&mut state, 120, 40);
        assert_eq!(state.pane.as_ref().map(|pane| pane.offset), Some(0));

        state.unmount_panels();
        state.app_render = true;
        frame_text(&mut state, 120, 40);

        let pane = state.pane.as_ref().expect("mounted");

        assert!(pane.offset > 0 && pane.offset == pane.bottom(), "following again: {pane:?}");
    }

    #[test]
    fn the_input_mode_banner_sits_in_the_row_above_the_panels_bottom_border() {
        for (columns, rows, lines) in [
            (120, 40, 2),
            (80, 24, 2),
            (99, 30, 2),
            (70, 24, 2),
            (60, 20, 2),
            (120, 40, 60),
            (80, 24, 60),
            (99, 30, 60),
            (70, 24, 60),
        ] {
            let mut state = tests::running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

            state.set_output(1, (0..lines).map(|line| format!("core: line {line}\n")).collect());
            state.selected = 1;
            state.view = View::Split;
            state.focus = Focus::Output;
            state.writable[1] = true;
            state.interactive = Some(1);

            let frame = tests::frame_text(&mut state, columns, rows);
            let banner = frame.iter().position(|row| row.contains("INTERACTIVE")).expect("the banner is drawn");

            assert!(frame[banner + 1].contains("Esc cancel | Enter send"), "{columns}x{rows}:\n{}", frame.join("\n"));
            assert!(!frame[banner].contains("Esc cancel"), "{columns}x{rows}:\n{}", frame.join("\n"));
        }
    }

    #[test]
    fn the_banner_stays_above_the_border_as_the_mode_starts_and_the_text_grows() {
        for (columns, rows) in [(80, 24), (120, 40), (99, 30), (70, 24)] {
            let mut state = tests::running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

            state.set_output(1, "core: compiling 12 files\ncore: your name? ".to_owned());
            state.selected = 1;
            state.view = View::Split;
            state.focus = Focus::Output;
            state.writable[1] = true;

            let before = tests::frame_text(&mut state, columns, rows);

            state.interactive = Some(1);

            let mut text = String::from("core: compiling 12 files\ncore: your name? bob\ngot: bob\ncore: keys> ");

            for step in 0..60 {
                text.push_str(&format!("\"\\u001b[{step}\" "));

                state.set_output(1, text.clone());
                state.app_render = true;

                tests::frame_text(&mut state, columns, rows);
                tests::frame_text(&mut state, columns, rows);

                let frame = tests::frame_text(&mut state, columns, rows);
                let banner = frame.iter().position(|row| row.contains("INTERACTIVE")).expect("the banner is drawn");

                assert!(
                    frame[banner + 1].contains("Esc cancel | Enter send") && !frame[banner].contains("Esc cancel"),
                    "{columns}x{rows} step {step}:\nbefore:\n{}\nnow:\n{}",
                    before.join("\n"),
                    frame.join("\n")
                );
            }
        }
    }

    #[test]
    fn the_banner_stays_above_the_border_while_the_raw_keys_come_in() {
        let tokens = [
            "\\u001b[A",
            "\\u001b[B",
            "\\u001b[C",
            "\\u001b[D",
            "\\u001b[H",
            "\\u001b[F",
            "\\u001b[5~",
            "\\u001b[6~",
            "\\u001b[3~",
            "\\t",
            "\\t",
            "\\u007f",
            "\\u007f",
            "\\u0001",
            "\\u000b",
            "\\n",
            "\\u0004",
            "\\u0003",
            "q",
            "?",
            "j",
            "i",
            "r",
            "R",
            "F",
            "1",
            " ",
            "/",
            "\u{e9}",
            "\u{65e5}",
            "j",
            "\\r",
            "\\u001b[A",
            "\\u001b[A",
            "\\r",
            "paste me",
            "!",
        ];

        for (columns, rows) in [(80, 24), (120, 40)] {
            let mut state = tests::running_state(&["app:build", "core:build", "docs:build", "utils:build"], &[0, 1, 2]);

            state.end_task(2, Phase::Success, 5);
            state.start_tasks(&[3], std::time::Instant::now());
            state.end_task(3, Phase::Success, 5);
            state.set_output(1, "core: compiling 12 files\r\ncore: your name? ".to_owned());
            state.selected = 1;
            state.view = View::Split;
            state.focus = Focus::Output;
            state.writable[1] = true;
            tests::frame_text(&mut state, columns, rows);
            state.interactive = Some(1);
            state.app_render = true;
            tests::frame_text(&mut state, columns, rows);

            let mut text = String::from("core: compiling 12 files\ncore: your name? bob\n\ngot: bob\ncore: keys> ");

            for (step, token) in tokens.iter().enumerate() {
                text.push_str(&format!("\"{token}\" "));
                state.set_output(1, text.clone());
                state.app_render = true;

                let frame = tests::frame_text(&mut state, columns, rows);
                let banner = frame.iter().position(|row| row.contains("INTERACTIVE")).expect("the banner is drawn");

                assert!(
                    frame[banner + 1].contains("Esc cancel | Enter send") && !frame[banner].contains("Esc cancel"),
                    "{columns}x{rows} step {step} {token}:\n{}",
                    frame.join("\n")
                );
            }

            // What the task prints once it has the last key arrives as a chunk of its own (Node commits every chunk).
            text.push_str("\r\nraw: done\r\n");
            state.set_output(1, text.clone());
            state.app_render = true;

            let frame = tests::frame_text(&mut state, columns, rows);

            assert!(frame.iter().any(|row| row.contains("raw: done")), "{columns}x{rows}:\n{}", frame.join("\n"));
            assert!(state.pane.as_ref().is_some_and(|pane| pane.offset == pane.bottom()), "followed to the bottom");
        }
    }

    /// Text is written by clusters of characters: a combining mark stays with its letter and a wide emoji advances two cells.
    #[test]
    fn text_is_written_by_grapheme_clusters() {
        let area = Rect::new(0, 0, 10, 1);
        let mut buffer = Buffer::empty(area);

        write(&mut buffer, area, 0, 0, "e\u{301}x\u{26a0}\u{fe0f}y", Style::new());

        assert_eq!(buffer[(0, 0)].symbol(), "e\u{301}");
        assert_eq!(buffer[(1, 0)].symbol(), "x");
        assert_eq!(buffer[(2, 0)].symbol(), "\u{26a0}\u{fe0f}");
        assert_eq!(buffer[(4, 0)].symbol(), "y");
    }
}
