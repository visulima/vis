//! A task's output as the output panel draws it: the text of Node's terminal buffer (`termbuf.rs`: the lines the task
//! left, with its SGR sequences kept in the text) turned into styled cells and wrapped to the width of the panel.
//!
//! Node does not run a terminal emulator for this: the panel's text is the buffer's string, handed to a `Text` node whose
//! wrap is `@visulima/string`'s `wordWrap` (`BREAK_WORDS`, no trimming), and the renderer paints what is left, a cell at a time.
//! So the same two steps are ported here, and no emulator crate is linked: the buffer already did what an emulator does to
//! the cursor, and the colours are the only escape sequences that remain.
//!
//! **Nothing a task writes reaches the terminal from here.** The text is parsed into cells (a grapheme and a style); every
//! escape sequence that is not a plain SGR is dropped whole, every control character is left out (a tab goes to the next
//! tab stop of eight as spaces), and the cells carry no byte that the view's own backend does not write itself.
//!
//! **Where it follows Node.** An open colour goes on at the next line (Node opens it again there),
//! a width counts ambiguous characters as one cell (`unicode-width`, as the rest of the view), `\p{White_Space}` of
//! JavaScript is the whitespace of the wrap, zero-width format characters are dropped before it, and the wrap is the
//! `BREAK_WORDS` mode: a word that fits is moved to the next line whole, a word wider than a line is cut at the width, and
//! whitespace is never trimmed (a line may start or end with it).

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::nodewidth::layout_width;

/// One cell of the panel: a character (and the zero-width ones that follow it) and what it is drawn with. `width` is how many
/// cells it is painted in; `layout` is how wide Node's text layout thinks it is (it counts an em dash or `•` as two, and
/// paints one), which is what the wrap goes by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) text: String,
    pub(super) width: u16,
    pub(super) layout: u16,
    pub(super) style: Style,
}

/// A row of the panel.
pub(super) type Line = Vec<Cell>;

/// How many cells a character takes (ambiguous ones one, wide ones two, marks and format characters none).
fn char_width(character: char) -> u16 {
    if character.is_ascii() {
        return u16::from(!character.is_ascii_control());
    }

    let mut buffer = [0_u8; 4];

    u16::try_from(Span::raw(&*character.encode_utf8(&mut buffer)).width()).unwrap_or(0)
}

/// How many cells a cluster of characters is painted in (at least one).
fn cluster_width(text: &str) -> u16 {
    u16::try_from(Span::raw(text).width()).unwrap_or(2).max(1)
}

/// `\s` of a JavaScript regular expression.
fn is_space(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// The characters `wordWrap` removes before it wraps (`removeZeroWidthCharacters`).
fn is_removed(character: char) -> bool {
    // The format characters Node's text layer draws nothing for (measured over every `\p{Cf}`: the others, the zero-width joiners among them, stay).
    matches!(
        character,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
    )
}

/// What `SGR` has set so far.
#[derive(Clone, Copy, Default)]
struct Pen {
    foreground: Option<Color>,
    background: Option<Color>,
    modifier: Modifier,
}

impl Pen {
    fn style(self) -> Style {
        let mut style = Style::new().add_modifier(self.modifier);

        if let Some(colour) = self.foreground {
            style = style.fg(colour);
        }

        if let Some(colour) = self.background {
            style = style.bg(colour);
        }

        style
    }

    /// Applies the parameters of one `CSI ... m`: a colon is a semicolon and an empty parameter is dropped, as Node's tokenizer reads them
    /// (`38:2::1:2:3` is `38;2;1;2;3`, `;31` is `31`), so what is left of none at all is `0`.
    fn apply(&mut self, parameters: &str) {
        let mut numbers: Vec<Option<u32>> =
            parameters.split([';', ':']).filter(|part| !part.is_empty()).map(|part| part.parse().ok()).collect();

        if numbers.is_empty() {
            numbers.push(Some(0));
        }

        let mut index = 0;

        while index < numbers.len() {
            let Some(code) = numbers[index] else {
                index += 1;

                continue;
            };

            index += 1;

            match code {
                0 => *self = Pen::default(),
                1 => self.modifier.insert(Modifier::BOLD),
                2 => self.modifier.insert(Modifier::DIM),
                3 => self.modifier.insert(Modifier::ITALIC),
                4 => self.modifier.insert(Modifier::UNDERLINED),
                7 => self.modifier.insert(Modifier::REVERSED),
                9 => self.modifier.insert(Modifier::CROSSED_OUT),
                22 => self.modifier.remove(Modifier::BOLD | Modifier::DIM),
                23 => self.modifier.remove(Modifier::ITALIC),
                24 => self.modifier.remove(Modifier::UNDERLINED),
                27 => self.modifier.remove(Modifier::REVERSED),
                29 => self.modifier.remove(Modifier::CROSSED_OUT),
                30..=37 => self.foreground = Some(named(code - 30, false)),
                39 => self.foreground = None,
                40..=47 => self.background = Some(named(code - 40, false)),
                49 => self.background = None,
                90..=97 => self.foreground = Some(named(code - 90, true)),
                100..=107 => self.background = Some(named(code - 100, true)),
                38 | 48 => {
                    let colour = match numbers.get(index).copied().flatten() {
                        Some(5) => {
                            let found = numbers.get(index + 1).copied().flatten().filter(|&n| n <= 255);

                            index += 2;
                            found.map(|n| Color::Indexed(n as u8))
                        }
                        Some(2) => {
                            let part =
                                |offset: usize| numbers.get(index + offset).copied().flatten().filter(|&n| n <= 255);
                            let found = part(1)
                                .zip(part(2))
                                .zip(part(3))
                                .map(|((r, g), b)| Color::Rgb(r as u8, g as u8, b as u8));

                            index += 4;
                            found
                        }
                        _ => {
                            index += 1;
                            None
                        }
                    };

                    if let Some(colour) = colour {
                        if code == 38 {
                            self.foreground = Some(colour);
                        } else {
                            self.background = Some(colour);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// The ANSI colour `index` (0 to 7), bright or not, as the colour a cell is written with (`30` to `37` and `90` to `97`).
fn named(index: u32, bright: bool) -> Color {
    match (index, bright) {
        (0, false) => Color::Black,
        (1, false) => Color::Red,
        (2, false) => Color::Green,
        (3, false) => Color::Yellow,
        (4, false) => Color::Blue,
        (5, false) => Color::Magenta,
        (6, false) => Color::Cyan,
        (_, false) => Color::Gray,
        (0, true) => Color::DarkGray,
        (1, true) => Color::LightRed,
        (2, true) => Color::LightGreen,
        (3, true) => Color::LightYellow,
        (4, true) => Color::LightBlue,
        (5, true) => Color::LightMagenta,
        (6, true) => Color::LightCyan,
        (_, true) => Color::White,
    }
}

/// The C0 controls a text node keeps none of: everything but tab, newline and ESC (which starts every escape sequence), and DEL.
fn is_stray_control(character: char) -> bool {
    matches!(character, '\u{0}'..='\u{8}' | '\u{b}'..='\u{1a}' | '\u{1c}'..='\u{1f}' | '\u{7f}')
}

/// Where the control string that starts before `from` ends: after BEL (when `bell` allows it), after `ST` (`U+009C`) or `ESC \`;
/// an `ESC ESC` in it is one escape (tmux doubles them). `None` when it has no end.
fn string_end(chars: &[char], from: usize, bell: bool) -> Option<usize> {
    let mut index = from;

    while index < chars.len() {
        match chars[index] {
            '\u{7}' if bell => return Some(index + 1),
            '\u{9c}' => return Some(index + 1),
            '\u{1b}' => match chars.get(index + 1) {
                Some('\u{1b}') => index += 1,
                Some('\\') => return Some(index + 2),
                _ => {}
            },
            _ => {}
        }

        index += 1;
    }

    None
}

/// The CSI sequence whose parameters start at `from`: its end, the parameters and its final character. `None` when it is malformed.
fn csi_at(chars: &[char], from: usize) -> Option<(usize, String, char, bool)> {
    let mut index = from;

    while chars.get(index).is_some_and(|c| ('\u{30}'..='\u{3f}').contains(c)) {
        index += 1;
    }

    let parameters: String = chars[from..index].iter().collect();
    let intermediates = index;

    while chars.get(index).is_some_and(|c| ('\u{20}'..='\u{2f}').contains(c)) {
        index += 1;
    }

    let last = chars.get(index).copied().filter(|c| ('\u{40}'..='\u{7e}').contains(c))?;

    Some((index + 1, parameters, last, index == intermediates))
}

/// What the text of the filter bar is drawn as: the text layer's rules (`sanitize`) and no colour (the bar paints its text with one
/// style), so a paste that holds escape sequences draws the text between them, a newline a new row, a tab four spaces.
pub(super) fn plain_text(text: &str) -> String {
    let sanitized = sanitize(text);
    let mut out = String::with_capacity(sanitized.len());
    let mut characters = sanitized.chars().peekable();

    while let Some(character) = characters.next() {
        if character == '\u{9b}' {
            for next in characters.by_ref() {
                if next == 'm' {
                    break;
                }
            }

            continue;
        }

        if character == '\u{1b}' && characters.peek() == Some(&'[') {
            // The SGR `sanitize` kept: up to its `m`.
            for next in characters.by_ref() {
                if next == 'm' {
                    break;
                }
            }

            continue;
        }

        out.push(character);
    }

    out
}

/// What Node's text layer makes of a task's text before it lays it out (`sanitizeAnsi` of `ink/sanitize-ansi.ts`, on `ansi-tokenizer.ts`, then
/// `squashTextNodes` for the tabs): plain SGR sequences stay (a C1 one is written as the ESC form), every other escape sequence and
/// control string (ESC or C1 introducers, up to their terminator) and every C1 control goes, the C0 controls that move or ring a terminal go
/// from the text, and a tab is four spaces. A sequence that is malformed ends the text there: what follows is dropped as one unsafe unit.
pub(super) fn sanitize(text: &str) -> String {
    if !text.chars().any(|c| c == '\u{1b}' || ('\u{80}'..='\u{9f}').contains(&c)) {
        return text.chars().filter(|&c| !is_stray_control(c)).collect::<String>().replace('\t', "    ");
    }

    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;

    while index < chars.len() {
        let character = chars[index];

        match character {
            '\u{1b}' => {
                let Some(&following) = chars.get(index + 1) else { break };

                if following == '[' {
                    let Some((end, parameters, last, plain)) = csi_at(&chars, index + 2) else { break };

                    if last == 'm' && plain && parameters.chars().all(|c| c.is_ascii_digit() || c == ':' || c == ';') {
                        out.push_str("\u{1b}[");
                        out.push_str(&parameters);
                        out.push('m');
                    }

                    index = end;
                } else if let Some(bell) = match following {
                    ']' => Some(true),
                    '^' | '_' | 'P' | 'X' => Some(false),
                    _ => None,
                } {
                    let Some(end) = string_end(&chars, index + 2, bell) else { break };

                    index = end;
                } else {
                    // `ESC`, intermediates (0x20 to 0x2f), a final (0x30 to 0x7e).
                    let mut end = index + 1;

                    while chars.get(end).is_some_and(|c| ('\u{20}'..='\u{2f}').contains(c)) {
                        end += 1;
                    }

                    match chars.get(end) {
                        Some(last) if ('\u{30}'..='\u{7e}').contains(last) => index = end + 1,
                        // An escape with intermediates and no final is a malformed control string; a lone ESC is ignored.
                        _ if ('\u{20}'..='\u{2f}').contains(&following) => break,
                        _ => index += 1,
                    }
                }
            }
            '\u{9b}' => {
                let Some((end, parameters, last, plain)) = csi_at(&chars, index + 1) else { break };

                // Kept in its own form: it colours what follows on its line and is not carried to the next (Node's carry reads the
                // `ESC [` form only).
                if last == 'm' && plain && parameters.chars().all(|c| c.is_ascii_digit() || c == ':' || c == ';') {
                    out.push('\u{9b}');
                    out.push_str(&parameters);
                    out.push('m');
                }

                index = end;
            }
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => {
                let Some(end) = string_end(&chars, index + 1, character == '\u{9d}') else { break };

                index = end;
            }
            // A lone string terminator and every other C1 control.
            '\u{80}'..='\u{9f}' => index += 1,
            '\t' => {
                out.push_str("    ");
                index += 1;
            }
            character if is_stray_control(character) => index += 1,
            character => {
                out.push(character);
                index += 1;
            }
        }
    }

    out
}

/// Parses the text of a task's output into its source lines of styled cells (one per `\n`).
pub(super) fn parse(text: &str) -> Vec<Line> {
    parse_clean(&sanitize(text))
}

/// The lines of text that has been through `sanitize`.
pub(super) fn parse_clean(clean: &str) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();

    // An open colour goes on at the next line (Node's `splitLinesKeepingSgr` opens it again there).
    let mut pen = Pen::default();

    for source in clean.split('\n') {
        lines.push(parse_line(source.strip_suffix('\r').unwrap_or(source), &mut pen));
    }

    lines
}

fn parse_line(source: &str, carried: &mut Pen) -> Line {
    let mut cells: Line = Vec::new();
    let mut after_joiner = false;
    let mut characters = source.chars().peekable();
    // What the cells of this line are drawn with: the carried style, and what a C1 SGR of this line adds, which the next line does not get.
    let mut line_pen = *carried;
    let pen = &mut line_pen;

    while let Some(character) = characters.next() {
        if character == '\u{9b}' {
            let mut parameters = String::new();

            for next in characters.by_ref() {
                if next == 'm' {
                    break;
                }

                parameters.push(next);
            }

            pen.apply(&parameters);

            continue;
        }

        if character == '\u{1b}' {
            // An escape sequence: SGR is kept as a style, everything else is dropped whole.
            match characters.peek() {
                Some('[') => {
                    characters.next();

                    let mut parameters = String::new();
                    let mut last = None;

                    for next in characters.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            last = Some(next);

                            break;
                        }

                        // Parameters and intermediates only: anything else ends the sequence without a final byte.
                        if !('\u{20}'..='\u{3f}').contains(&next) {
                            break;
                        }

                        parameters.push(next);
                    }

                    if last == Some('m') && parameters.chars().all(|c| c.is_ascii_digit() || c == ';' || c == ':') {
                        pen.apply(&parameters);
                        carried.apply(&parameters);
                    }
                }
                Some(']' | 'P' | '_' | '^' | 'X') => {
                    // A string sequence runs to BEL or ST.
                    characters.next();

                    while let Some(next) = characters.next() {
                        if next == '\u{7}' || (next == '\u{1b}' && characters.peek() == Some(&'\\')) {
                            if next == '\u{1b}' {
                                characters.next();
                            }

                            break;
                        }
                    }
                }
                Some(_) => {
                    characters.next();
                }
                None => {}
            }

            continue;
        }

        if character.is_control() || is_removed(character) {
            continue;
        }

        // An emoji sequence is one cell: the joiner and what follows it, a skin tone, the emoji presentation selector and
        // the marks that follow a character all become part of the cell before them (Node measures the sequence as one emoji).
        let joined = std::mem::take(&mut after_joiner) || ('\u{1f3fb}'..='\u{1f3ff}').contains(&character);

        if character == '\u{200d}' {
            if let Some(previous) = cells.last_mut() {
                previous.text.push(character);
                after_joiner = true;
            }

            continue;
        }

        let width = char_width(character);

        if joined || width == 0 || character == '\u{fe0f}' {
            if let Some(previous) = cells.last_mut() {
                let first = previous.text.chars().next().unwrap_or(' ');

                // The sequence is one emoji, two columns wide: after a joiner or a skin tone, with the selector on a character that
                // is not ASCII, and a keycap (a digit, `#` or `*` with the enclosing mark).
                let keycap = character == '\u{20e3}' && matches!(first, '0'..='9' | '#' | '*');
                let emoji = joined || (character == '\u{fe0f}' && !first.is_ascii()) || keycap;

                previous.text.push(character);
                previous.layout = if emoji {
                    previous.layout.max(2)
                } else {
                    previous.layout.saturating_add(layout_width(character))
                };
                previous.width = cluster_width(&previous.text);
            }

            continue;
        }

        cells.push(Cell { text: character.to_string(), width, layout: layout_width(character), style: pen.style() });
    }

    cells
}

fn width_of(cells: &[Cell]) -> usize {
    cells.iter().map(|cell| usize::from(cell.layout)).sum()
}

/// Cuts `cells` into rows of at most `width` cells, never splitting a cell (`wordWrap`'s `STRICT_WIDTH`).
fn cut(cells: &[Cell], width: usize) -> Vec<Line> {
    let mut rows: Vec<Line> = Vec::new();
    let mut row: Line = Vec::new();
    let mut used = 0;

    for cell in cells {
        let cell_width = usize::from(cell.layout);

        if used + cell_width > width && !row.is_empty() {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }

        row.push(cell.clone());
        used += cell_width;

        // A full row ends at once unless it was the last cell (the text after it starts a new row).
        if used == width {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }
    }

    if !row.is_empty() {
        rows.push(row);
    }

    rows
}

/// Pushes the run `cells[from..to]` (no whitespace in it) as one token, or, when it has a character above U+02FF, cut around each
/// character that is laid out wider than one column.
fn split_word<'a>(cells: &'a [Cell], from: usize, to: usize, tokens: &mut Vec<&'a [Cell]>) {
    let run = &cells[from..to];

    if run.iter().all(|cell| cell.text.chars().all(|character| u32::from(character) <= 0x2ff)) {
        tokens.push(run);

        return;
    }

    let mut group = from;

    for (offset, cell) in run.iter().enumerate() {
        if cell.layout > 1 {
            if group < from + offset {
                tokens.push(&cells[group..from + offset]);
            }

            tokens.push(&cells[from + offset..from + offset + 1]);
            group = from + offset + 1;
        }
    }

    if group < to {
        tokens.push(&cells[group..to]);
    }
}

/// Wraps one source line to `width` cells: `BREAK_WORDS` without trimming.
fn wrap_line(cells: &[Cell], width: usize) -> Vec<Line> {
    if cells.is_empty() {
        return vec![Vec::new()];
    }

    // The tokens: each whitespace character alone, and the runs between them; a run with a character above U+02FF is cut around
    // each of its characters that are laid out wider than one column (so a line of Chinese breaks anywhere, and a dash is a word).
    let mut tokens: Vec<&[Cell]> = Vec::new();
    let mut start = 0;
    let space = |cell: &Cell| cell.text.chars().next().is_some_and(is_space);
    for (index, cell) in cells.iter().enumerate() {
        if space(cell) {
            if start < index {
                split_word(cells, start, index, &mut tokens);
            }

            tokens.push(&cells[index..=index]);
            start = index + 1;
        }
    }

    if start < cells.len() {
        split_word(cells, start, cells.len(), &mut tokens);
    }

    let mut rows: Vec<Line> = Vec::new();
    let mut row: Line = Vec::new();
    let mut used = 0;

    for token in tokens {
        let token_width = width_of(token);

        if token_width > width {
            if !row.is_empty() {
                rows.push(std::mem::take(&mut row));
            }

            let mut parts = cut(token, width);

            if let Some(last) = parts.pop() {
                rows.append(&mut parts);
                used = width_of(&last);
                row = last;
            } else {
                used = 0;
            }

            continue;
        }

        if used + token_width > width && used > 0 {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }

        row.extend(token.iter().cloned());
        used += token_width;
    }

    if !row.is_empty() {
        rows.push(row);
    }

    if rows.is_empty() {
        rows.push(Vec::new());
    }

    rows
}

/// The rows the panel shows for `lines` at `width` cells (each source line wrapped on its own).
pub(super) fn wrap(lines: &[Line], width: usize, escaped: bool) -> Vec<Line> {
    wrap_with(lines, width, Some(escaped))
}

/// The rows the layout measures a text as: Node's `measureTextNode` wraps whatever is wider than the room as the layout counts it,
/// with no cheap test first, so a text that is drawn on one row (below) can be laid out as two.
pub(super) fn wrap_measured(lines: &[Line], width: usize) -> Vec<Line> {
    wrap_with(lines, width, None)
}

/// `escaped` is whether the text has a control character (the escape of a style code), or `None` to measure.
fn wrap_with(lines: &[Line], width: usize, escaped: Option<bool>) -> Vec<Line> {
    // Wrapping into no room keeps the text as it is (Node's `wrapText` does the same for a width of zero or less).
    if width == 0 {
        return lines.to_vec();
    }

    // Drawing wraps only text that might not fit (`mightExceedWidth`): a text with a control character in it (the escape of a style code)
    // or a full-width character, or a line of more code points than the room has. What passes that is measured as the layout measures
    // it, an em dash or an arrow as two; a plain text that does not pass is drawn as it is, whatever it measures.
    if let Some(escaped) = escaped {
        let code_points =
            lines.iter().map(|line| line.iter().map(|cell| cell.text.chars().count()).sum::<usize>()).max();
        let wide = lines.iter().flatten().any(|cell| cell.text.chars().any(|character| char_width(character) == 2));

        if !(escaped || wide || code_points.unwrap_or(0) > width) {
            return lines.to_vec();
        }
    }

    let natural =
        lines.iter().map(|line| line.iter().map(|cell| usize::from(cell.layout)).sum::<usize>()).max().unwrap_or(0);

    if natural <= width {
        return lines.to_vec();
    }

    let mut rows: Vec<Line> = lines.iter().flat_map(|line| wrap_line(line, width)).collect();

    // `wrapText` takes the last line break off what it wrapped.
    if lines.len() > 1 && lines.last().is_some_and(Vec::is_empty) && rows.last().is_some_and(Vec::is_empty) {
        rows.pop();
    }

    rows
}

/// Whether the text, as the text layer leaves it (`sanitize`: the style codes that survive are escapes), has a control character the
/// renderer's cheap width test stops at: anything but the line break.
pub(super) fn has_controls(text: &str) -> bool {
    controls(&sanitize(text))
}

/// The same for text that has been through `sanitize` already.
pub(super) fn controls(clean: &str) -> bool {
    clean.chars().any(|character| character.is_control() && !matches!(character, '\n' | '\r'))
}

/// A plain text wrapped to `width` cells, as the rows' text (the header of the compact list measures and draws its two texts so).
pub(super) fn wrap_plain(text: &str, width: usize) -> Vec<String> {
    wrap(&parse(text), width, has_controls(text))
        .iter()
        .map(|row| row.iter().map(|cell| cell.text.as_str()).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, width: usize) -> Vec<String> {
        wrap(&parse(text), width, has_controls(text))
            .iter()
            .map(|row| row.iter().map(|cell| cell.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn a_styled_text_is_measured_with_its_ambiguous_characters_as_two_wide_and_a_plain_one_is_not() {
        // Captured against Node (`help-narrow-cached`): `\u{2193}/j Move down` in a box 14 wide wraps when it carries style codes (the
        // renderer's code-point prefilter lets it through and the arrow counts two) and does not when it is plain.
        assert_eq!(rows("\u{1b}[2m \u{2193}/j Move down\u{1b}[22m", 14), [" \u{2193}/j Move ", "down"]);
        assert_eq!(rows(" \u{2193}/j Move down", 14), [" \u{2193}/j Move down"]);
    }

    #[test]
    fn a_text_with_an_escape_or_a_wide_character_skips_the_cheap_width_test_even_when_nothing_is_styled() {
        // The renderer's code-point test lets a plain text of no more code points than the room through, and stops at a control
        // character (a reset is one) and at a wide character: there the text is measured as the layout measures it, an arrow as two.
        assert_eq!(rows("\u{1b}[0m \u{2193}/j Move down", 14), [" \u{2193}/j Move ", "down"]);
        assert_eq!(rows("a\u{2193}", 2), ["a\u{2193}"]);
        assert_eq!(rows("\u{65e5}\u{2193}", 3).len(), 2);
    }

    #[test]
    fn the_cheap_width_test_looks_at_the_text_the_text_layer_leaves_and_at_code_points() {
        // Checked against Node's own renderer: a bell is dropped before the test, a pictograph with a variation selector is two cells
        // and no full-width code point, and a plain text that fits by code points is drawn whole although the layout measures it
        // as two rows (`wrap_measured`).
        assert_eq!(rows("ab \u{2014} cd\u{7}e", 8), ["ab \u{2014} cde"]);
        assert_eq!(rows("\u{26a0}\u{fe0f} old \u{2014} use", 12), ["\u{26a0}\u{fe0f} old \u{2014} use"]);
        assert_eq!(rows("ab \u{2014} cde", 8), ["ab \u{2014} cde"]);
        assert_eq!(wrap_measured(&parse("ab \u{2014} cde"), 8).len(), 2);
    }

    #[test]
    fn a_line_that_fits_is_one_row_and_an_empty_line_is_an_empty_row() {
        assert_eq!(rows("abc\n\nde", 10), ["abc", "", "de"]);
        assert_eq!(rows("a\n", 10), ["a", ""]);
    }

    #[test]
    fn words_move_to_the_next_row_whole_and_whitespace_is_kept() {
        assert_eq!(rows("hello world this is a test", 10), ["hello ", "world this", " is a test"]);
        assert_eq!(rows("  indented line here", 8), ["  ", "indented", " line ", "here"]);
        assert_eq!(rows("a b  c   d", 3), ["a b", "  c", "   ", "d"]);
        assert_eq!(rows("ab   cd", 4), ["ab  ", " cd"]);
    }

    #[test]
    fn a_word_wider_than_the_row_is_cut_at_the_width() {
        assert_eq!(rows("averyveryverylongwordthatexceeds", 10), ["averyveryv", "erylongwor", "dthatexcee", "ds"]);
    }

    #[test]
    fn wide_characters_take_two_cells_and_are_not_split() {
        assert_eq!(rows("日本語のテキストです", 6), ["日本語", "のテキ", "ストで", "す"]);
        assert_eq!(rows("日本語", 5), ["日本", "語"]);
    }

    #[test]
    fn colours_set_the_style_and_an_open_one_goes_on_at_the_next_line() {
        let lines = parse("\u{1b}[31mred\u{1b}[0m plain\n\u{1b}[1;38;5;196mone\ntwo");

        assert_eq!(lines[0][0].style, Style::new().fg(Color::Red));
        assert_eq!(lines[0][4].style, Style::new());
        assert_eq!(lines[1][0].style, Style::new().add_modifier(Modifier::BOLD).fg(Color::Indexed(196)));
        assert_eq!(
            lines[2][0].style,
            Style::new().add_modifier(Modifier::BOLD).fg(Color::Indexed(196)),
            "a colour that is still open goes on at the next line"
        );
    }

    #[test]
    fn a_c1_sgr_colours_its_line_only_and_an_esc_sgr_goes_on_at_the_next_line() {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let c1 = parse("a\u{9b}1mb\nnext");

        assert_eq!(c1[0][1].style, bold);
        assert_eq!(c1[1][0].style, Style::new(), "Node's carry reads the ESC form only");

        let esc = parse("a\u{1b}[1mb\nnext");

        assert_eq!(esc[1][0].style, bold);

        // The C1 form is turned off by an ESC one and by a C1 one, and stays out of the bar's text.
        let mixed = parse("\u{9b}1mA\nB\u{9b}22mC");

        assert_eq!((mixed[0][0].style, mixed[1][0].style, mixed[1][1].style), (bold, Style::new(), Style::new()));
        assert_eq!(plain_text("a\u{9b}1mb"), "ab");
    }

    #[test]
    fn nothing_but_plain_sgr_survives() {
        // A C1 `CSI` takes the `f` after it as its final: the sequence is not an SGR and goes whole.
        let text =
            "a\u{1b}]0;title\u{7}b\u{1b}[?1049hc\u{1b}[2Jd\u{1b}Pq\u{1b}\\e\u{7}\u{8}\u{7f}\u{9b}f\u{1b}[38;2;1;2;3mg";
        let joined: String = rows(text, 80).concat();

        assert_eq!(joined, "abcdeg");
        assert!(wrap(&parse(text), 80, has_controls(text))
            .iter()
            .flatten()
            .all(|cell| !cell.text.chars().any(char::is_control)));
    }

    #[test]
    fn a_tab_is_four_spaces_wherever_it_is() {
        assert_eq!(rows("ab\tc", 80), ["ab    c"]);
        assert_eq!(rows("1234567\tX", 80), ["1234567    X"]);
    }

    /// 78 texts with tabs, control characters, C1 controls, escape sequences (well-formed and not) and Unicode forms, at width 60, rendered
    /// by Node's own `Text` (`corpus/output-sanitize.mjs.in`).
    #[test]
    fn the_text_layer_sanitizes_as_node_does() {
        #[derive(serde::Deserialize)]
        struct Case {
            text: String,
            width: usize,
            rows: Vec<String>,
        }

        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../../tests/fixtures/output_sanitize_corpus.json"))
                .expect("the corpus");

        assert_eq!(cases.len(), 78);

        let wrong: Vec<String> = cases
            .iter()
            .filter_map(|case| {
                let rows: Vec<String> = wrap(&parse(&case.text), case.width, has_controls(&case.text))
                    .iter()
                    .map(|row| row.iter().map(|cell| cell.text.as_str()).collect::<String>().trim_end().to_owned())
                    .collect();

                (rows != case.rows).then(|| format!("{:?}\n  node {:?}\n  here {:?}", case.text, case.rows, rows))
            })
            .collect();

        assert!(wrong.is_empty(), "{} of 78 differ:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// 700 texts (colours, wide characters, marks, long words, runs of spaces) at widths 4 to 40, rendered by Node's own `Text`
    /// in a bordered box of that width: every row it draws (blank ones at the end too), trailing spaces dropped.
    #[test]
    fn the_wrap_gives_the_rows_node_draws() {
        #[derive(serde::Deserialize)]
        struct Case {
            text: String,
            width: usize,
            rows: Vec<String>,
        }

        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../../tests/fixtures/output_wrap_corpus.json")).expect("the corpus");

        assert_eq!(cases.len(), 700);

        let mut wrong = Vec::new();

        for (index, case) in cases.iter().enumerate() {
            let rows: Vec<String> = wrap(&parse(&case.text), case.width, has_controls(&case.text))
                .iter()
                .map(|row| row.iter().map(|cell| cell.text.as_str()).collect::<String>().trim_end().to_owned())
                .collect();
            let expected = case.rows.clone();

            if rows != expected {
                wrong.push(format!(
                    "case {index} (width {}): {:?}\n  node {:?}\n  here {:?}",
                    case.width, case.text, case.rows, rows
                ));
            }
        }

        assert!(
            wrong.is_empty(),
            "{} of 700 differ:\n{}",
            wrong.len(),
            wrong.iter().take(6).cloned().collect::<Vec<_>>().join("\n")
        );
    }

    #[test]
    fn marks_join_the_cell_before_and_format_characters_vanish() {
        let lines = parse("e\u{301}x\u{200b}y");

        assert_eq!(lines[0].len(), 3);
        assert_eq!(lines[0][0].text, "e\u{301}");
    }
}
