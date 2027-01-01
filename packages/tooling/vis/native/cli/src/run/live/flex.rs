//! The part of the flexbox algorithm of the layout engine that Node's live view lays itself out with, in the single precision the layout engine computes
//! in: boxes that are rows or columns with a fixed, percent or content size, a flex grow and shrink, padding, border, a
//! margin, `justify-content` and `align-items`, and leaves that measure themselves (text). What it leaves out is what the
//! view's tree does not use: wrapping, gaps, absolute boxes, minimum and maximum sizes, baselines, aspect ratios.
//!
//! Why a port and not a formula per case: the stacked layout, a list that scrolls and a header that wraps depend on how
//! the layout engine resolves *negative* free space (a flex shrink in proportion to each basis), on measuring a box at most so large
//! (`AtMost`), on a box that is measured at most 0 collapsing to nothing, and on a box that cannot shrink below its padding
//! and border. Those are not rules of the view; the view only builds the tree. `tests/fixtures/flex_corpus.json` holds
//! random trees laid out by the layout engine itself (`tests/run_tui/corpus/flex.mjs.in`), and the unit test below holds this port to
//! them: every node's rounded position and size.
//!
//! The order of the steps is the engine's (its layout step, then its cache), and so are its quirks: a column that is measured at most
//! so tall is not clamped to it unless a child grows; the children's flex basis is measured with the container's own
//! available size, not what the siblings leave; the single flexible child of a container of fixed size has a basis of 0.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// A length that is not known (the engine's undefined).
pub(super) const UNDEFINED: f32 = f32::NAN;

const EPSILON: f32 = 0.0001;

/// What a number given to a layout call means.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    /// Take the content's size.
    Undefined,
    /// This size, exactly.
    Exactly,
    /// The content's size, but at most this (a measure function must honour it; a container does not clamp to it).
    AtMost,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Dim {
    Auto,
    Points(f32),
    Percent(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Justify {
    Start,
    Center,
    /// Only the corpus of the tests uses these three.
    #[cfg_attr(not(test), allow(dead_code))]
    End,
    #[cfg_attr(not(test), allow(dead_code))]
    SpaceBetween,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Align {
    Stretch,
    #[cfg_attr(not(test), allow(dead_code))]
    Start,
    Center,
    #[cfg_attr(not(test), allow(dead_code))]
    End,
}

/// The style of a box, as the renderer sets it on a layout node (`flexShrink` is 1 unless said otherwise, `flexGrow` 0).
#[derive(Clone, Copy, Debug)]
pub(super) struct Style {
    pub(super) direction: Direction,
    pub(super) grow: f32,
    pub(super) shrink: f32,
    pub(super) width: Dim,
    pub(super) height: Dim,
    /// Left, top, right, bottom.
    pub(super) padding: [f32; 4],
    pub(super) border: [f32; 4],
    pub(super) margin: [f32; 4],
    pub(super) justify: Justify,
    pub(super) align: Align,
    /// `overflow: scroll` (the one that changes how a box is sized; `hidden` does not).
    pub(super) scroll: bool,
}

impl Default for Style {
    fn default() -> Style {
        Style {
            direction: Direction::Row,
            grow: 0.0,
            shrink: 1.0,
            width: Dim::Auto,
            height: Dim::Auto,
            padding: [0.0; 4],
            border: [0.0; 4],
            margin: [0.0; 4],
            justify: Justify::Start,
            align: Align::Stretch,
            scroll: false,
        }
    }
}

/// Measures a leaf: the content width and height it takes under these constraints (`width`, its mode, `height`, its mode).
pub(super) type Measure = Box<dyn Fn(f32, Mode, f32, Mode) -> (f32, f32)>;

pub(super) type Id = usize;

/// The result of a layout, in whole cells and relative to the parent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Layout {
    pub(super) left: f32,
    pub(super) top: f32,
    pub(super) width: f32,
    pub(super) height: f32,
}

/// What the nodes of a laid out tree remember, by their place in it (the indices of the children from the root down), with a hash
/// of what is below and at them: a later tree takes the cache of a node that is at the same place and unchanged, as the renderer
/// keeps a node that React did not change. A node whose own box, text or anything below it changed is a dirty one and forgets.
#[derive(Clone, Debug, Default)]
pub(super) struct Memory(HashMap<Vec<u16>, Remembered>);

/// A node's hash, cache and the box it was laid out as (a node that answers from its cache is not laid out again, and keeps it).
#[derive(Clone, Debug)]
struct Remembered {
    hash: u64,
    cache: Cache,
    layout: Layout,
    measured: (f32, f32),
}

/// One result the engine keeps of a layout call: the size it was given and the size it came to (`CachedMeasurement`).
#[derive(Clone, Copy, Debug)]
pub(super) struct Entry {
    width: f32,
    height: f32,
    width_mode: Mode,
    height_mode: Mode,
    computed: (f32, f32),
}

/// What a node remembers between layout calls: the result of its last layout and up to eight measurements. A node that was laid
/// out and is not marked dirty answers a later call from these, and a later call may be answered by a result that was measured
/// for another size that rounds to the same cell count (`can_use_cached`): that is how a box keeps the size it had.
#[derive(Clone, Debug, Default)]
pub(super) struct Cache {
    layout: Option<Entry>,
    measurements: Vec<Entry>,
    next: usize,
}

/// How many measurements a node keeps (`YG_MAX_CACHED_RESULT_COUNT`).
const MAX_CACHED: usize = 8;

struct Node {
    style: Style,
    children: Vec<Id>,
    measure: Option<Measure>,
    layout: Layout,
    measured: (f32, f32),
    flex_basis: f32,
    cache: Cache,
    /// Marked dirty: new, or changed since it was last laid out. A dirty node is visited once per layout and forgets what it cached.
    dirty: bool,
    /// The layout call (`Tree::generation`) this node was last visited in.
    generation: u32,
    /// What a node that measures itself measures (a hash of its text): two leaves with one key measure alike.
    key: u64,
}

/// A tree of boxes and the engine that lays it out.
pub(super) struct Tree {
    nodes: Vec<Node>,
    parents: HashMap<Id, Id>,
    /// The number of the layout call that is running (`gCurrentGenerationCount`).
    generation: u32,
}

fn is_undefined(value: f32) -> bool {
    value.is_nan()
}

fn equal(a: f32, b: f32) -> bool {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => true,
        (false, false) => (a - b).abs() < EPSILON,
        _ => false,
    }
}

/// The larger of two lengths: an undefined operand gives way to the other.
fn fmax(a: f32, b: f32) -> f32 {
    match (a.is_nan(), b.is_nan()) {
        (false, false) => a.max(b),
        (true, _) => b,
        (false, true) => a,
    }
}

fn fmin(a: f32, b: f32) -> f32 {
    match (a.is_nan(), b.is_nan()) {
        (false, false) => a.min(b),
        (true, _) => b,
        (false, true) => a,
    }
}

impl Tree {
    pub(super) fn new() -> Tree {
        Tree { nodes: Vec::new(), parents: HashMap::new(), generation: 0 }
    }

    /// A box, appended to the tree; `children` are boxes already made.
    pub(super) fn add(&mut self, style: Style, children: &[Id]) -> Id {
        let id = self.nodes.len();

        for &child in children {
            self.parents.insert(child, id);
        }

        self.nodes.push(Node {
            style,
            children: children.to_vec(),
            measure: None,
            layout: Layout::default(),
            measured: (0.0, 0.0),
            flex_basis: UNDEFINED,
            cache: Cache::default(),
            dirty: true,
            generation: 0,
            key: 0,
        });

        id
    }

    /// A leaf that measures itself (a measure function; the renderer's text nodes).
    pub(super) fn leaf(&mut self, style: Style, measure: Measure) -> Id {
        let id = self.add(style, &[]);

        self.nodes[id].measure = Some(measure);

        id
    }

    /// What the leaf measures, as a number: a tree that is laid out again takes the caches of the leaves that measure what they did.
    pub(super) fn keyed(&mut self, id: Id, key: u64) -> Id {
        self.nodes[id].key = key;

        id
    }

    pub(super) fn layout(&self, id: Id) -> Layout {
        self.nodes[id].layout
    }

    pub(super) fn children(&self, id: Id) -> &[Id] {
        &self.nodes[id].children
    }

    fn style(&self, id: Id) -> &Style {
        &self.nodes[id].style
    }

    fn is_root(&self, id: Id) -> bool {
        !self.parents.contains_key(&id)
    }

    fn resolve_grow(&self, id: Id) -> f32 {
        if self.is_root(id) {
            0.0
        } else {
            self.style(id).grow
        }
    }

    fn resolve_shrink(&self, id: Id) -> f32 {
        if self.is_root(id) {
            0.0
        } else {
            self.style(id).shrink
        }
    }

    fn is_flexible(&self, id: Id) -> bool {
        self.resolve_grow(id) != 0.0 || self.resolve_shrink(id) != 0.0
    }

    fn leading(edges: &[f32; 4], direction: Direction) -> f32 {
        match direction {
            Direction::Row => edges[0],
            Direction::Column => edges[1],
        }
    }

    fn trailing(edges: &[f32; 4], direction: Direction) -> f32 {
        match direction {
            Direction::Row => edges[2],
            Direction::Column => edges[3],
        }
    }

    fn padding_and_border(&self, id: Id, axis: Direction) -> f32 {
        let style = self.style(id);

        Self::leading(&style.padding, axis)
            + Self::trailing(&style.padding, axis)
            + Self::leading(&style.border, axis)
            + Self::trailing(&style.border, axis)
    }

    fn leading_padding_and_border(&self, id: Id, axis: Direction) -> f32 {
        let style = self.style(id);

        Self::leading(&style.padding, axis) + Self::leading(&style.border, axis)
    }

    fn trailing_padding_and_border(&self, id: Id, axis: Direction) -> f32 {
        let style = self.style(id);

        Self::trailing(&style.padding, axis) + Self::trailing(&style.border, axis)
    }

    fn margin_for_axis(&self, id: Id, axis: Direction) -> f32 {
        let style = self.style(id);

        Self::leading(&style.margin, axis) + Self::trailing(&style.margin, axis)
    }

    /// A size bound by its box: a size is at least the padding and border of its axis (there are no minimum and maximum sizes).
    fn bound_axis(&self, id: Id, axis: Direction, value: f32) -> f32 {
        fmax(value, self.padding_and_border(id, axis))
    }

    fn dimension(&self, id: Id, axis: Direction) -> Dim {
        match axis {
            Direction::Row => self.style(id).width,
            Direction::Column => self.style(id).height,
        }
    }

    /// `isStyleDimensionDefined`: a size in points, or a percentage of an owner whose size is known.
    fn is_dimension_defined(&self, id: Id, axis: Direction, owner: f32) -> bool {
        match self.dimension(id, axis) {
            Dim::Auto => false,
            Dim::Points(value) => value >= 0.0,
            Dim::Percent(value) => value >= 0.0 && !is_undefined(owner),
        }
    }

    fn resolve_dimension(&self, id: Id, axis: Direction, owner: f32) -> f32 {
        match self.dimension(id, axis) {
            Dim::Auto => UNDEFINED,
            Dim::Points(value) => value,
            Dim::Percent(value) => {
                if is_undefined(owner) {
                    UNDEFINED
                } else {
                    value * owner / 100.0
                }
            }
        }
    }

    fn child_alignment(&self, node: Id) -> Align {
        self.style(node).align
    }

    /// Lays the tree out in a box of `width` x `height`  and puts it on the cell grid.
    pub(super) fn calculate(&mut self, root: Id, width: f32, height: f32) {
        let (mut available_width, mut width_mode) = (width, Mode::Exactly);
        let (mut available_height, mut height_mode) = (height, Mode::Exactly);

        if self.is_dimension_defined(root, Direction::Row, width) {
            available_width =
                self.resolve_dimension(root, Direction::Row, width) + self.margin_for_axis(root, Direction::Row);
        } else if is_undefined(width) {
            width_mode = Mode::Undefined;
        }

        if self.is_dimension_defined(root, Direction::Column, height) {
            available_height =
                self.resolve_dimension(root, Direction::Column, height) + self.margin_for_axis(root, Direction::Column);
        } else if is_undefined(height) {
            height_mode = Mode::Undefined;
        }

        self.generation += 1;

        self.layout_node(root, available_width, available_height, width_mode, height_mode, width, height, true);

        let style = *self.style(root);

        self.nodes[root].layout.left = style.margin[0];
        self.nodes[root].layout.top = style.margin[1];

        self.round(root, 0.0, 0.0);
    }

    /// The rounding to the cell grid (a scale of 1): a node's edges are rounded in absolute terms, a text node's left edge down and
    /// its right edge up (when its width is not whole).
    fn round(&mut self, id: Id, absolute_left: f32, absolute_top: f32) {
        let layout = self.nodes[id].layout;
        let absolute_node_left = absolute_left + layout.left;
        let absolute_node_top = absolute_top + layout.top;
        let text = self.nodes[id].measure.is_some();
        let fraction = |value: f32| {
            let part = value % 1.0;

            !equal(part, 0.0) && !equal(part, 1.0)
        };
        let has_fractional_width = fraction(layout.width);
        let has_fractional_height = fraction(layout.height);
        let node = &mut self.nodes[id];

        node.layout.left = round_value(layout.left, false, text);
        node.layout.top = round_value(layout.top, false, text);

        let right = absolute_node_left + layout.width;
        let bottom = absolute_node_top + layout.height;

        node.layout.width = round_value(right, text && has_fractional_width, text && !has_fractional_width)
            - round_value(absolute_node_left, false, text);
        node.layout.height = round_value(bottom, text && has_fractional_height, text && !has_fractional_height)
            - round_value(absolute_node_top, false, text);

        for child in self.nodes[id].children.clone() {
            self.round(child, absolute_node_left, absolute_node_top);
        }
    }

    /// A hash of the box and the text of a node and of everything below it.
    fn subtree_hash(&self, id: Id, hashes: &mut HashMap<Id, u64>) -> u64 {
        let node = &self.nodes[id];
        let style = &node.style;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let dim = |hasher: &mut std::collections::hash_map::DefaultHasher, dim: Dim| match dim {
            Dim::Auto => 0_u8.hash(hasher),
            Dim::Points(value) => (1_u8, value.to_bits()).hash(hasher),
            Dim::Percent(value) => (2_u8, value.to_bits()).hash(hasher),
        };

        std::mem::discriminant(&style.direction).hash(&mut hasher);
        (style.grow.to_bits(), style.shrink.to_bits(), style.scroll).hash(&mut hasher);
        dim(&mut hasher, style.width);
        dim(&mut hasher, style.height);

        for edges in [&style.padding, &style.border, &style.margin] {
            edges.map(f32::to_bits).hash(&mut hasher);
        }

        std::mem::discriminant(&style.justify).hash(&mut hasher);
        std::mem::discriminant(&style.align).hash(&mut hasher);
        (node.key, node.measure.is_some(), node.children.len()).hash(&mut hasher);

        for &child in &node.children {
            self.subtree_hash(child, hashes).hash(&mut hasher);
        }

        let hash = hasher.finish();

        hashes.insert(id, hash);

        hash
    }

    /// What every node of the tree, as it was laid out, remembers.
    pub(super) fn remember(&self, root: Id) -> Memory {
        fn walk(
            tree: &Tree,
            id: Id,
            path: &mut Vec<u16>,
            hashes: &HashMap<Id, u64>,
            out: &mut HashMap<Vec<u16>, Remembered>,
        ) {
            let node = &tree.nodes[id];

            out.insert(
                path.clone(),
                Remembered {
                    hash: hashes[&id],
                    cache: node.cache.clone(),
                    layout: node.layout,
                    measured: node.measured,
                },
            );

            for (at, &child) in tree.nodes[id].children.iter().enumerate() {
                path.push(at as u16);
                walk(tree, child, path, hashes, out);
                path.pop();
            }
        }

        let mut hashes = HashMap::new();
        let mut out = HashMap::new();

        self.subtree_hash(root, &mut hashes);
        walk(self, root, &mut Vec::new(), &hashes, &mut out);

        Memory(out)
    }

    /// The nodes that stand at the same place as a node of the tree `memory` is from, and are unchanged with everything below them,
    /// are the same nodes: they answer from what those remembered (a changed node is left dirty, which forgets).
    pub(super) fn recall(&mut self, root: Id, memory: &Memory) {
        fn walk(tree: &mut Tree, id: Id, path: &mut Vec<u16>, hashes: &HashMap<Id, u64>, memory: &Memory) {
            if let Some(before) = memory.0.get(path.as_slice()) {
                if before.hash == hashes[&id] {
                    let node = &mut tree.nodes[id];

                    node.cache = before.cache.clone();
                    node.layout = before.layout;
                    node.measured = before.measured;
                    node.dirty = false;
                }
            }

            for (at, child) in tree.nodes[id].children.clone().into_iter().enumerate() {
                path.push(at as u16);
                walk(tree, child, path, hashes, memory);
                path.pop();
            }
        }

        if memory.0.is_empty() {
            return;
        }

        let mut hashes = HashMap::new();

        self.subtree_hash(root, &mut hashes);
        walk(self, root, &mut Vec::new(), &hashes, memory);
    }

    /// The layout cache of a node: the result of an earlier call that this one may take instead of measuring again. A node with a
    /// measure function takes a result that was measured for another size when both round to the same whole cells, or the size
    /// it came to is the one asked for (`canUseCachedMeasurement`); any other takes a result of exactly the same size.
    fn cached(&self, id: Id, key: Entry, perform: bool) -> Option<(f32, f32)> {
        let cache = &self.nodes[id].cache;

        if self.nodes[id].measure.is_some() {
            let margin = (self.margin_for_axis(id, Direction::Row), self.margin_for_axis(id, Direction::Column));

            return cache
                .layout
                .iter()
                .chain(cache.measurements.iter().take(cache.next))
                .find(|last| can_use_cached(key, **last, margin))
                .map(|last| last.computed);
        }

        let same = |last: &Entry| {
            equal(last.width, key.width)
                && equal(last.height, key.height)
                && last.width_mode == key.width_mode
                && last.height_mode == key.height_mode
        };

        if perform {
            cache.layout.filter(same).map(|last| last.computed)
        } else {
            cache.measurements.iter().take(cache.next).find(|last| same(last)).map(|last| last.computed)
        }
    }

    /// The cache of a node's measurements and layout, then the algorithm (`calculateLayoutInternal`).
    #[allow(clippy::too_many_arguments)]
    fn layout_node(
        &mut self,
        id: Id,
        available_width: f32,
        available_height: f32,
        width_mode: Mode,
        height_mode: Mode,
        owner_width: f32,
        owner_height: f32,
        perform: bool,
    ) {
        let key =
            Entry { width: available_width, height: available_height, width_mode, height_mode, computed: (0.0, 0.0) };
        let visit = self.nodes[id].dirty && self.nodes[id].generation != self.generation;

        // A dirty node that is visited for the first time in this layout forgets what it knew.
        if visit {
            let cache = &mut self.nodes[id].cache;

            cache.next = 0;
            cache.layout = None;
            cache.measurements.clear();
        }

        let cached = self.cached(id, key, perform);

        if let (false, Some(size)) = (visit, cached) {
            self.nodes[id].measured = size;
        } else {
            self.layout_impl(
                id,
                available_width,
                available_height,
                width_mode,
                height_mode,
                owner_width,
                owner_height,
                perform,
            );

            if cached.is_none() {
                let size = self.nodes[id].measured;
                let entry = Entry { computed: size, ..key };
                let cache = &mut self.nodes[id].cache;

                if perform {
                    cache.layout = Some(entry);
                } else {
                    if cache.next + 1 > MAX_CACHED {
                        cache.next = 0;
                    }

                    if cache.next < cache.measurements.len() {
                        cache.measurements[cache.next] = entry;
                    } else {
                        cache.measurements.push(entry);
                    }

                    cache.next += 1;
                }
            }
        }

        if perform {
            let (width, height) = self.nodes[id].measured;

            self.nodes[id].layout.width = width;
            self.nodes[id].layout.height = height;
            self.nodes[id].dirty = false;
        }

        self.nodes[id].generation = self.generation;
    }

    fn set_measured(&mut self, id: Id, width: f32, height: f32) {
        self.nodes[id].measured = (width, height);
    }

    /// The algorithm: measure, flex basis, free space, justify, align, final size.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn layout_impl(
        &mut self,
        id: Id,
        available_width: f32,
        available_height: f32,
        width_mode: Mode,
        height_mode: Mode,
        _owner_width: f32,
        _owner_height: f32,
        perform: bool,
    ) {
        let margin_row = self.margin_for_axis(id, Direction::Row);
        let margin_column = self.margin_for_axis(id, Direction::Column);
        let padding_border_row = self.padding_and_border(id, Direction::Row);
        let padding_border_column = self.padding_and_border(id, Direction::Column);

        // A leaf measures itself.
        if self.nodes[id].measure.is_some() {
            let inner_width = if is_undefined(available_width) {
                available_width
            } else {
                fmax(0.0, available_width - margin_row - padding_border_row)
            };
            let inner_height = if is_undefined(available_height) {
                available_height
            } else {
                fmax(0.0, available_height - margin_column - padding_border_column)
            };

            if width_mode == Mode::Exactly && height_mode == Mode::Exactly {
                let width = self.bound_axis(id, Direction::Row, available_width - margin_row);
                let height = self.bound_axis(id, Direction::Column, available_height - margin_column);

                self.set_measured(id, width, height);
            } else {
                let measure = self.nodes[id].measure.as_ref().expect("a measure function");
                let (measured_width, measured_height) = measure(inner_width, width_mode, inner_height, height_mode);
                let width = self.bound_axis(
                    id,
                    Direction::Row,
                    if matches!(width_mode, Mode::Undefined | Mode::AtMost) {
                        measured_width + padding_border_row
                    } else {
                        available_width - margin_row
                    },
                );
                let height = self.bound_axis(
                    id,
                    Direction::Column,
                    if matches!(height_mode, Mode::Undefined | Mode::AtMost) {
                        measured_height + padding_border_column
                    } else {
                        available_height - margin_column
                    },
                );

                self.set_measured(id, width, height);
            }

            return;
        }

        // A box with no children is its padding and border, unless it was given a size.
        if self.nodes[id].children.is_empty() {
            let width = self.bound_axis(
                id,
                Direction::Row,
                if matches!(width_mode, Mode::Undefined | Mode::AtMost) {
                    padding_border_row
                } else {
                    available_width - margin_row
                },
            );
            let height = self.bound_axis(
                id,
                Direction::Column,
                if matches!(height_mode, Mode::Undefined | Mode::AtMost) {
                    padding_border_column
                } else {
                    available_height - margin_column
                },
            );

            self.set_measured(id, width, height);

            return;
        }

        // A measurement of a box whose size is settled needs no children: a size of at most nothing is nothing.
        if !perform {
            let nothing =
                (!is_undefined(available_width) && width_mode == Mode::AtMost && available_width - margin_row <= 0.0)
                    || (!is_undefined(available_height)
                        && height_mode == Mode::AtMost
                        && available_height - margin_column <= 0.0)
                    || (width_mode == Mode::Exactly && height_mode == Mode::Exactly);

            if nothing {
                let width = self.bound_axis(
                    id,
                    Direction::Row,
                    if is_undefined(available_width) || (width_mode == Mode::AtMost && available_width < 0.0) {
                        0.0
                    } else {
                        available_width - margin_row
                    },
                );
                let height = self.bound_axis(
                    id,
                    Direction::Column,
                    if is_undefined(available_height) || (height_mode == Mode::AtMost && available_height < 0.0) {
                        0.0
                    } else {
                        available_height - margin_column
                    },
                );

                self.set_measured(id, width, height);

                return;
            }
        }

        let style = *self.style(id);
        let main_axis = style.direction;
        let cross_axis = if main_axis == Direction::Row { Direction::Column } else { Direction::Row };
        let is_main_row = main_axis == Direction::Row;
        let padding_border_main = self.padding_and_border(id, main_axis);
        let padding_border_cross = self.padding_and_border(id, cross_axis);
        let leading_padding_border_main = self.leading_padding_and_border(id, main_axis);
        let leading_padding_border_cross = self.leading_padding_and_border(id, cross_axis);
        let main_mode = if is_main_row { width_mode } else { height_mode };
        let cross_mode = if is_main_row { height_mode } else { width_mode };

        // The room inside: what is available less the margin, padding and border (never negative).
        let inner = |available: f32, margin: f32, padding_border: f32| {
            let value = available - margin - padding_border;

            if is_undefined(value) {
                value
            } else {
                fmax(value, 0.0)
            }
        };
        let available_inner_width = inner(available_width, margin_row, padding_border_row);
        let available_inner_height = inner(available_height, margin_column, padding_border_column);
        let mut available_inner_main = if is_main_row { available_inner_width } else { available_inner_height };
        let available_inner_cross = if is_main_row { available_inner_height } else { available_inner_width };

        // Step 2: the basis of every child. A single flexible child of a container whose size is given has a basis of 0.
        let children = self.nodes[id].children.clone();
        let mut single_flex = None;

        if main_mode == Mode::Exactly {
            for &child in &children {
                if self.is_flexible(child) {
                    if single_flex.is_some() || self.resolve_grow(child) == 0.0 || self.resolve_shrink(child) == 0.0 {
                        single_flex = None;

                        break;
                    }

                    single_flex = Some(child);
                }
            }
        }

        for &child in &children {
            if Some(child) == single_flex {
                self.nodes[child].flex_basis = 0.0;
            } else {
                self.compute_basis(
                    id,
                    child,
                    available_inner_width,
                    width_mode,
                    available_inner_height,
                    height_mode,
                    available_inner_width,
                    available_inner_height,
                );
            }
        }

        // Step 3: one line holds every child.
        let mut size_consumed = 0.0_f32;
        let mut total_grow = 0.0_f32;
        let mut total_shrink_scaled = 0.0_f32;

        for &child in &children {
            let basis = self.nodes[child].flex_basis;
            let margin_main = self.margin_for_axis(child, main_axis);

            size_consumed += basis + margin_main;

            if self.is_flexible(child) {
                total_grow += self.resolve_grow(child);
                total_shrink_scaled += -self.resolve_shrink(child) * basis;
            }
        }

        // Step 4: the free space on the main axis.
        let mut size_based_on_content = false;

        if main_mode != Mode::Exactly {
            if total_grow == 0.0 || self.resolve_grow(id) == 0.0 {
                // Nothing to grow, or the box cannot: the space used is all the space it needs.
                available_inner_main = size_consumed;
            }

            size_based_on_content = true;
        }

        let mut remaining = if !size_based_on_content && !is_undefined(available_inner_main) {
            available_inner_main - size_consumed
        } else if size_consumed < 0.0 {
            -size_consumed
        } else {
            0.0
        };

        let original_remaining = remaining;

        // Step 5: resolve the flexible lengths in two passes.
        let can_skip_flex = !perform && cross_mode == Mode::Exactly;

        if can_skip_flex {
            // Nothing is laid out: the children are as long as they asked to be.
            for &child in &children {
                let basis = self.nodes[child].flex_basis;

                if is_main_row {
                    self.nodes[child].measured.0 = basis;
                } else {
                    self.nodes[child].measured.1 = basis;
                }
            }
        } else {
            let mut delta_shrink = 0.0_f32;
            let mut delta_grow = 0.0_f32;
            let mut delta_free = 0.0_f32;

            for &child in &children {
                let basis = self.nodes[child].flex_basis;

                if remaining < 0.0 {
                    let scaled = -self.resolve_shrink(child) * basis;

                    if !is_undefined(scaled) && scaled != 0.0 {
                        let base = basis + remaining / total_shrink_scaled * scaled;
                        let bound = self.bound_axis(child, main_axis, base);

                        if !is_undefined(base) && !is_undefined(bound) && base != bound {
                            delta_free += bound - basis;
                            delta_shrink -= scaled;
                        }
                    }
                } else if remaining > 0.0 {
                    let grow = self.resolve_grow(child);

                    if !is_undefined(grow) && grow != 0.0 {
                        let base = basis + remaining / total_grow * grow;
                        let bound = self.bound_axis(child, main_axis, base);

                        if !is_undefined(base) && !is_undefined(bound) && base != bound {
                            delta_free += bound - basis;
                            delta_grow -= grow;
                        }
                    }
                }
            }

            total_shrink_scaled += delta_shrink;
            total_grow += delta_grow;
            remaining -= delta_free;

            let mut delta_free_space = 0.0_f32;

            for &child in &children {
                let basis = self.nodes[child].flex_basis;
                let mut updated = basis;

                if remaining < 0.0 {
                    let scaled = -self.resolve_shrink(child) * basis;

                    if scaled != 0.0 {
                        let size = if total_shrink_scaled == 0.0 {
                            basis + scaled
                        } else {
                            basis + (remaining / total_shrink_scaled) * scaled
                        };

                        updated = self.bound_axis(child, main_axis, size);
                    }
                } else if remaining > 0.0 {
                    let grow = self.resolve_grow(child);

                    if !is_undefined(grow) && grow != 0.0 {
                        updated = self.bound_axis(child, main_axis, basis + remaining / total_grow * grow);
                    }
                }

                delta_free_space += updated - basis;

                let margin_main = self.margin_for_axis(child, main_axis);
                let margin_cross = self.margin_for_axis(child, cross_axis);
                let child_main = updated + margin_main;
                let defined = self.is_dimension_defined(child, cross_axis, available_inner_cross);
                let (child_cross, child_cross_mode) = if !is_undefined(available_inner_cross)
                    && !defined
                    && cross_mode == Mode::Exactly
                    && self.child_alignment(id) == Align::Stretch
                {
                    (available_inner_cross, Mode::Exactly)
                } else if !defined {
                    (
                        available_inner_cross,
                        if is_undefined(available_inner_cross) { Mode::Undefined } else { Mode::AtMost },
                    )
                } else {
                    let size = self.resolve_dimension(child, cross_axis, available_inner_cross) + margin_cross;
                    let loose_percent =
                        matches!(self.dimension(child, cross_axis), Dim::Percent(_)) && cross_mode != Mode::Exactly;

                    (size, if is_undefined(size) || loose_percent { Mode::Undefined } else { Mode::Exactly })
                };
                let requires_stretch = !defined && self.child_alignment(id) == Align::Stretch;
                let (child_width, child_height, child_width_mode, child_height_mode) = if is_main_row {
                    (child_main, child_cross, Mode::Exactly, child_cross_mode)
                } else {
                    (child_cross, child_main, child_cross_mode, Mode::Exactly)
                };

                self.layout_node(
                    child,
                    child_width,
                    child_height,
                    child_width_mode,
                    child_height_mode,
                    available_inner_width,
                    available_inner_height,
                    perform && !requires_stretch,
                );
            }

            remaining = original_remaining - delta_free_space;
        }

        // Step 6: justify the main axis. A box measured at most so large keeps no space to distribute.
        if main_mode == Mode::AtMost && remaining > 0.0 {
            remaining = 0.0;
        }

        let mut leading_main = 0.0_f32;
        let mut between_main = 0.0_f32;

        match style.justify {
            Justify::Start => {}
            Justify::Center => leading_main = remaining / 2.0,
            Justify::End => leading_main = remaining,
            Justify::SpaceBetween => {
                if children.len() > 1 {
                    between_main = fmax(remaining, 0.0) / (children.len() - 1) as f32;
                }
            }
        }

        let mut main_dim = leading_padding_border_main + leading_main;
        let mut cross_dim = 0.0_f32;

        for &child in &children {
            let margin_leading_main = Self::leading(&self.style(child).margin, main_axis);
            let position = main_dim + margin_leading_main;

            if perform {
                match main_axis {
                    Direction::Row => self.nodes[child].layout.left = position,
                    Direction::Column => self.nodes[child].layout.top = position,
                }
            }

            let measured = self.nodes[child].measured;
            let main_size = if is_main_row { measured.0 } else { measured.1 } + self.margin_for_axis(child, main_axis);
            let cross_size =
                if is_main_row { measured.1 } else { measured.0 } + self.margin_for_axis(child, cross_axis);

            main_dim += between_main + main_size;
            cross_dim = fmax(cross_dim, cross_size);
        }

        main_dim += self.trailing_padding_and_border(id, main_axis);

        let mut container_cross = available_inner_cross;

        if matches!(cross_mode, Mode::Undefined | Mode::AtMost) {
            container_cross = self.bound_axis(id, cross_axis, cross_dim + padding_border_cross) - padding_border_cross;
        }

        if cross_mode == Mode::Exactly {
            cross_dim = available_inner_cross;
        }

        cross_dim = self.bound_axis(id, cross_axis, cross_dim + padding_border_cross) - padding_border_cross;

        // Step 7: the cross axis. A child with no size of its own stretches to the line.
        if perform {
            for &child in &children {
                let defined = self.is_dimension_defined(child, cross_axis, available_inner_cross);
                let margin_leading_cross = Self::leading(&self.style(child).margin, cross_axis);
                let mut leading_cross = leading_padding_border_cross + margin_leading_cross;

                match self.child_alignment(id) {
                    Align::Stretch => {
                        if !defined {
                            let measured = self.nodes[child].measured;
                            let child_main = (if is_main_row { measured.0 } else { measured.1 })
                                + self.margin_for_axis(child, main_axis);
                            let child_cross = cross_dim;

                            let (width, height) =
                                if is_main_row { (child_main, child_cross) } else { (child_cross, child_main) };

                            self.layout_node(
                                child,
                                width,
                                height,
                                Mode::Exactly,
                                Mode::Exactly,
                                available_inner_width,
                                available_inner_height,
                                true,
                            );
                        }
                    }
                    Align::Start => {}
                    Align::Center | Align::End => {
                        let measured = self.nodes[child].measured;
                        let size = (if is_main_row { measured.1 } else { measured.0 })
                            + self.margin_for_axis(child, cross_axis);
                        let rest = container_cross - size;

                        leading_cross += if self.child_alignment(id) == Align::Center { rest / 2.0 } else { rest };
                    }
                }

                match cross_axis {
                    Direction::Row => self.nodes[child].layout.left = leading_cross,
                    Direction::Column => self.nodes[child].layout.top = leading_cross,
                }
            }
        }

        let total_line_cross = cross_dim;
        let max_line_main = main_dim;

        // Step 9: the final size.
        let width = self.bound_axis(id, Direction::Row, available_width - margin_row);
        let height = self.bound_axis(id, Direction::Column, available_height - margin_column);

        self.set_measured(id, width, height);

        let (mut width, mut height) = (width, height);
        let main_size = if main_mode == Mode::Undefined || (!style.scroll && main_mode == Mode::AtMost) {
            Some(self.bound_axis(id, main_axis, max_line_main))
        } else if main_mode == Mode::AtMost && style.scroll {
            Some(fmax(fmin(available_inner_main + padding_border_main, max_line_main), padding_border_main))
        } else {
            None
        };

        if let Some(size) = main_size {
            if is_main_row {
                width = size;
            } else {
                height = size;
            }
        }

        let cross_size = if cross_mode == Mode::Undefined || (!style.scroll && cross_mode == Mode::AtMost) {
            Some(self.bound_axis(id, cross_axis, total_line_cross + padding_border_cross))
        } else if cross_mode == Mode::AtMost && style.scroll {
            Some(fmax(
                fmin(available_inner_cross + padding_border_cross, total_line_cross + padding_border_cross),
                padding_border_cross,
            ))
        } else {
            None
        };

        if let Some(size) = cross_size {
            if is_main_row {
                height = size;
            } else {
                width = size;
            }
        }

        self.set_measured(id, width, height);
    }

    /// The flex basis of a child: how big a child wants to be on the main axis, measured within what its parent has.
    #[allow(clippy::too_many_arguments)]
    fn compute_basis(
        &mut self,
        parent: Id,
        child: Id,
        width: f32,
        width_mode: Mode,
        height: f32,
        height_mode: Mode,
        owner_width: f32,
        owner_height: f32,
    ) {
        let main_axis = self.style(parent).direction;
        let is_main_row = main_axis == Direction::Row;
        let row_defined = self.is_dimension_defined(child, Direction::Row, owner_width);
        let column_defined = self.is_dimension_defined(child, Direction::Column, owner_height);
        if is_main_row && row_defined {
            let size = self.resolve_dimension(child, Direction::Row, owner_width);

            self.nodes[child].flex_basis = fmax(size, self.padding_and_border(child, Direction::Row));
        } else if !is_main_row && column_defined {
            let size = self.resolve_dimension(child, Direction::Column, owner_height);

            self.nodes[child].flex_basis = fmax(size, self.padding_and_border(child, Direction::Column));
        } else {
            let mut child_width = UNDEFINED;
            let mut child_height = UNDEFINED;
            let mut child_width_mode = Mode::Undefined;
            let mut child_height_mode = Mode::Undefined;
            let margin_row = self.margin_for_axis(child, Direction::Row);
            let margin_column = self.margin_for_axis(child, Direction::Column);

            if row_defined {
                child_width = self.resolve_dimension(child, Direction::Row, owner_width) + margin_row;
                child_width_mode = Mode::Exactly;
            }

            if column_defined {
                child_height = self.resolve_dimension(child, Direction::Column, owner_height) + margin_column;
                child_height_mode = Mode::Exactly;
            }

            // The parent's overflow (not the child's) decides whether the child is measured within what the parent has.
            let parent_scroll = self.style(parent).scroll;

            if ((!is_main_row && parent_scroll) || !parent_scroll) && is_undefined(child_width) && !is_undefined(width)
            {
                child_width = width;
                child_width_mode = Mode::AtMost;
            }

            if ((is_main_row && parent_scroll) || !parent_scroll) && is_undefined(child_height) && !is_undefined(height)
            {
                child_height = height;
                child_height_mode = Mode::AtMost;
            }

            // A child with no size across that stretches is measured exactly with what the parent has.
            let has_exact_width = !is_undefined(width) && width_mode == Mode::Exactly;
            let stretch = self.child_alignment(parent) == Align::Stretch;

            if !is_main_row && !row_defined && has_exact_width && stretch && child_width_mode != Mode::Exactly {
                child_width = width;
                child_width_mode = Mode::Exactly;
            }

            let has_exact_height = !is_undefined(height) && height_mode == Mode::Exactly;

            if is_main_row && !column_defined && has_exact_height && stretch && child_height_mode != Mode::Exactly {
                child_height = height;
                child_height_mode = Mode::Exactly;
            }

            self.layout_node(
                child,
                child_width,
                child_height,
                child_width_mode,
                child_height_mode,
                owner_width,
                owner_height,
                false,
            );

            let measured = self.nodes[child].measured;
            let size = if is_main_row { measured.0 } else { measured.1 };

            self.nodes[child].flex_basis = fmax(size, self.padding_and_border(child, main_axis));
        }
    }
}

/// `canUseCachedMeasurement`: whether a result measured for `last` answers a call for `key`.
fn can_use_cached(key: Entry, last: Entry, margin: (f32, f32)) -> bool {
    if last.computed.0 < 0.0 || last.computed.1 < 0.0 {
        return false;
    }

    let on_grid = |value: f32| if value.is_nan() { value } else { round_value(value, false, false) };
    let compatible = |mode: Mode, size: f32, last_mode: Mode, last_size: f32, last_computed: f32, margin: f32| {
        let same = last_mode == mode && equal(on_grid(last_size), on_grid(size));
        let room = size - margin;
        let exact_and_matches = mode == Mode::Exactly && equal(room, last_computed);
        let unspecified_and_fits = mode == Mode::AtMost
            && last_mode == Mode::Undefined
            && (room >= last_computed || equal(room, last_computed));
        let stricter_and_valid = last_mode == Mode::AtMost
            && mode == Mode::AtMost
            && !last_size.is_nan()
            && !room.is_nan()
            && !last_computed.is_nan()
            && last_size > room
            && (last_computed <= room || equal(room, last_computed));

        same || exact_and_matches || unspecified_and_fits || stricter_and_valid
    };

    compatible(key.width_mode, key.width, last.width_mode, last.width, last.computed.0, margin.0)
        && compatible(key.height_mode, key.height, last.height_mode, last.height, last.computed.1, margin.1)
}

/// A value on the cell grid (a scale of 1).
fn round_value(value: f32, force_ceil: bool, force_floor: bool) -> f32 {
    let mut fraction = value % 1.0;

    if fraction < 0.0 {
        fraction += 1.0;
    }

    let base = value - fraction;

    if equal(fraction, 0.0) {
        base
    } else if equal(fraction, 1.0) || force_ceil {
        base + 1.0
    } else if force_floor {
        base
    } else {
        base + if fraction >= 0.5 || equal(fraction, 0.5) { 1.0 } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// A column of `count` glyphs beside a window of `height` rows (`ScrollView`'s bar), the way the renderer builds it; the glyphs
    /// measure two wide, so one does not fit the bar's column and takes two rows. `carried` are the caches of the same glyphs in the
    /// tree of the layout before.
    fn bar(count: usize, height: f32, carried: &Memory) -> (Tree, Vec<Id>, Memory) {
        let mut tree = Tree::new();
        let kids: Vec<Id> = (0..count)
            .map(|_| {
                let kid = tree.leaf(
                    Style::default(),
                    Box::new(
                        |width, mode, _, _| {
                            if mode == Mode::Undefined || width >= 2.0 {
                                (2.0, 1.0)
                            } else {
                                (1.0, 2.0)
                            }
                        },
                    ),
                );

                tree.keyed(kid, 1)
            })
            .collect();
        let bar = tree.add(
            Style { direction: Direction::Column, shrink: 0.0, width: Dim::Points(1.0), ..Style::default() },
            &kids,
        );
        let controlled = tree.add(Style { grow: 1.0, ..Style::default() }, &[]);
        let wrapper = tree.add(Style { grow: 1.0, ..Style::default() }, &[controlled, bar]);
        let root = tree.add(
            Style {
                direction: Direction::Column,
                width: Dim::Points(10.0),
                height: Dim::Points(height),
                ..Style::default()
            },
            &[wrapper],
        );

        tree.recall(root, carried);
        tree.calculate(root, UNDEFINED, UNDEFINED);

        let memory = tree.remember(root);

        (tree, kids, memory)
    }

    fn rows(tree: &Tree, kids: &[Id]) -> Vec<(i32, i32)> {
        kids.iter().map(|&kid| (tree.layout(kid).top as i32, tree.layout(kid).height as i32)).collect()
    }

    #[test]
    fn a_glyph_column_that_lost_its_last_glyphs_keeps_the_sizes_the_first_ones_had() {
        // Laid out by the layout engine itself, a tree that is kept: the glyphs that stay answer from what they measured, because the
        // size asked of them rounds to the one they were measured at (`canUseCachedMeasurement`), so they keep the rows of the
        // layout with twelve glyphs. A column built anew has one row each.
        let twelve = |height: f32| -> Vec<(i32, i32)> {
            let (tree, kids, _) = bar(12, height, &Memory::default());
            rows(&tree, &kids)
        };
        let expected: [(f32, [(i32, i32); 12]); 4] = [
            (8.0, [(0, 1), (0, 2), (1, 1), (2, 1), (2, 2), (3, 1), (4, 1), (4, 2), (5, 1), (6, 1), (6, 2), (7, 1)]),
            (9.0, [(0, 1), (0, 2), (1, 2), (2, 1), (3, 1), (3, 2), (4, 2), (5, 1), (6, 1), (6, 2), (7, 2), (8, 1)]),
            (10.0, [(0, 1), (0, 2), (1, 2), (2, 2), (3, 2), (4, 1), (5, 1), (5, 2), (6, 2), (7, 2), (8, 2), (9, 1)]),
            (6.0, [(0, 1), (0, 1), (1, 1), (1, 1), (2, 1), (2, 1), (3, 1), (3, 1), (4, 1), (4, 1), (5, 1), (5, 1)]),
        ];

        for (height, rows_of_twelve) in expected {
            assert_eq!(twelve(height), rows_of_twelve, "twelve glyphs in {height} rows");

            let (_, _, memory) = bar(12, height, &Memory::default());
            let (kept, kept_kids, _) = bar(8, height, &memory);

            assert_eq!(rows(&kept, &kept_kids), rows_of_twelve[..8], "eight glyphs that stay, in {height} rows");

            let (fresh, fresh_kids, _) = bar(8, height, &Memory::default());

            if height == 8.0 {
                assert!(
                    rows(&fresh, &fresh_kids).iter().enumerate().all(|(at, row)| *row == (at as i32, 1)),
                    "a column built anew has one row each"
                );
            }
        }
    }

    #[test]
    fn a_measurement_the_ring_has_gone_round_past_is_not_looked_at() {
        // Eight measurements are kept and the ninth starts again at the first slot; the lookup only sees the slots written since
        // (`nextCachedMeasurementsIndex`), as the layout engine's does. Laid out by the engine with the same resizes: a glyph column
        // of twelve glyphs beside a window that goes through seven heights.
        let expected: [[(i32, i32); 12]; 7] = [
            [(0, 1), (0, 2), (1, 2), (2, 2), (3, 2), (4, 1), (5, 1), (5, 2), (6, 2), (7, 2), (8, 2), (9, 1)],
            [(0, 1), (0, 2), (1, 2), (2, 2), (3, 2), (4, 1), (5, 1), (5, 2), (6, 2), (7, 2), (8, 2), (9, 1)],
            [(0, 1), (0, 2), (1, 2), (2, 2), (3, 2), (4, 1), (5, 1), (5, 2), (6, 2), (7, 2), (8, 2), (9, 1)],
            [(0, 1), (0, 2), (1, 2), (2, 2), (3, 2), (4, 1), (5, 1), (5, 2), (6, 2), (7, 2), (8, 2), (9, 1)],
            [(0, 2), (1, 3), (3, 2), (4, 3), (6, 2), (7, 3), (9, 3), (11, 2), (12, 3), (14, 2), (15, 3), (17, 2)],
            [(0, 2), (1, 3), (3, 2), (4, 3), (6, 2), (7, 3), (9, 3), (11, 2), (12, 3), (14, 2), (15, 3), (17, 2)],
            [(0, 2), (1, 3), (3, 3), (5, 3), (7, 3), (9, 3), (11, 3), (13, 3), (15, 3), (17, 3), (19, 3), (21, 2)],
        ];
        let mut memory = Memory::default();

        for (height, want) in [10.0, 12.0, 14.0, 17.0, 19.0, 20.0, 23.0].into_iter().zip(expected) {
            let (tree, kids, next) = bar(12, height, &memory);

            memory = next;
            assert_eq!(rows(&tree, &kids), want, "a window of {height} rows after the ones before it");
        }

        assert!(memory.0.values().all(|remembered| remembered.cache.next <= MAX_CACHED));
    }

    fn number(value: &Value) -> f32 {
        value.as_f64().expect("a number") as f32
    }

    fn edges(value: &Value) -> [f32; 4] {
        let list = value.as_array().expect("four edges");

        [number(&list[0]), number(&list[1]), number(&list[2]), number(&list[3])]
    }

    fn dimension(value: &Value) -> Dim {
        if let Some(points) = value.get("p") {
            Dim::Points(number(points))
        } else if let Some(percent) = value.get("pc") {
            Dim::Percent(number(percent))
        } else {
            Dim::Auto
        }
    }

    /// The text the corpus measures: words of these lengths, wrapped greedily at the width it is given.
    fn text(words: Vec<usize>) -> Measure {
        Box::new(move |width, mode, _, _| {
            let natural = words.iter().sum::<usize>() + words.len() - 1;

            if mode == Mode::Undefined || is_undefined(width) || width <= 0.0 || natural as f32 <= width {
                return (natural as f32, 1.0);
            }

            let max = width.floor() as usize;
            let mut widest = 0;
            let mut lines = 1;
            let mut line = 0;

            for &word in &words {
                if line == 0 {
                    line = word;
                } else if line + 1 + word <= max {
                    line += 1 + word;
                } else {
                    widest = widest.max(line);
                    lines += 1;
                    line = word;
                }
            }

            (widest.max(line) as f32, lines as f32)
        })
    }

    fn build(tree: &mut Tree, spec: &Value) -> Id {
        let mut style = Style {
            grow: number(&spec["grow"]),
            shrink: number(&spec["shrink"]),
            width: dimension(&spec["w"]),
            height: dimension(&spec["h"]),
            padding: edges(&spec["pad"]),
            border: edges(&spec["border"]),
            margin: edges(&spec["margin"]),
            align: match spec["align"].as_str().expect("align") {
                "start" => Align::Start,
                "center" => Align::Center,
                "end" => Align::End,
                _ => Align::Stretch,
            },
            ..Style::default()
        };

        if let Some(words) = spec.get("measure") {
            let words =
                words.as_array().expect("words").iter().map(|word| word.as_u64().expect("a length") as usize).collect();

            return tree.leaf(style, text(words));
        }

        style.direction = if spec["dir"] == "column" { Direction::Column } else { Direction::Row };
        style.justify = match spec["justify"].as_str().expect("justify") {
            "center" => Justify::Center,
            "end" => Justify::End,
            "between" => Justify::SpaceBetween,
            _ => Justify::Start,
        };
        style.scroll = spec["scroll"] == true;

        let children: Vec<Id> =
            spec["children"].as_array().expect("children").iter().map(|child| build(tree, child)).collect();

        tree.add(style, &children)
    }

    fn collect(tree: &Tree, id: Id, out: &mut Vec<[f32; 4]>) {
        let layout = tree.layout(id);

        out.push([layout.left, layout.top, layout.width, layout.height]);

        for &child in tree.children(id) {
            collect(tree, child, out);
        }
    }

    /// Random trees laid out by the layout engine itself (`tests/run_tui/corpus/flex.mjs.in`): every node's rounded position and size. A handful of
    /// the trees differ (four of 380): text that wraps in a box that has shrunk below the width of its longest word.
    #[test]
    fn the_engine_lays_boxes_out_the_way_the_original_does() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../tests/fixtures/flex_corpus.json")).expect("the corpus");
        let mut wrong = Vec::new();

        for (index, case) in cases.iter().enumerate() {
            let mut tree = Tree::new();
            let root = build(&mut tree, &case["spec"]);
            let width = case["width"].as_f64().map_or(UNDEFINED, |value| value as f32);
            let height = case["height"].as_f64().map_or(UNDEFINED, |value| value as f32);

            tree.calculate(root, width, height);

            let mut got = Vec::new();

            collect(&tree, root, &mut got);

            let want: Vec<[f32; 4]> = case["layout"]
                .as_array()
                .expect("layout")
                .iter()
                .map(|node| {
                    let list = node.as_array().expect("a node");

                    [number(&list[0]), number(&list[1]), number(&list[2]), number(&list[3])]
                })
                .collect();

            if got != want {
                wrong.push(index);
            }
        }

        // The trees that differ are known and stay as they are (text wrapping into a box that shrank below its longest word).
        assert_eq!(wrong, [97, 217, 369, 370], "of {} trees", cases.len());
    }
}
