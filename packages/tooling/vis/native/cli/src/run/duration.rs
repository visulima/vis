//! `formatMs` of the static renderer (`src/tui/pretty-time.ts`): `@visulima/humanizer`'s `duration` with the two
//! largest of the units `h`, `m`, `s` and `ms`, rounded, as ` h`, ` m`, ` s` and ` ms` joined by a space.

/// The units in the order the humanizer takes them, with their length in milliseconds.
const UNITS: [(&str, f64); 4] = [(" h", 3_600_000.0), (" m", 60_000.0), (" s", 1000.0), (" ms", 1.0)];

/// How many non-zero units are printed.
const LARGEST: usize = 2;

/// `formatMs(milliseconds)`, e.g. `0 ms`, `1 s 1 ms`, `2 m`, `1 h 500 ms`.
pub(super) fn format_ms(milliseconds: u64) -> String {
    let mut counts = [0.0_f64; UNITS.len()];
    let mut rest = milliseconds as f64;

    // The pieces: each unit takes the whole times it fits, the last one the rest.
    for (index, (_, measure)) in UNITS.iter().enumerate() {
        let count = if index == UNITS.len() - 1 { rest / measure } else { (rest / measure).floor() };

        counts[index] = count;
        rest -= count * measure;
    }

    // The units after the second non-zero one are folded into it.
    let mut left = LARGEST;

    for index in 0..UNITS.len() {
        if counts[index] == 0.0 {
            continue;
        }

        left -= 1;

        if left == 0 {
            for later in index + 1..UNITS.len() {
                counts[index] += counts[later] * UNITS[later].1 / UNITS[index].1;
                counts[later] = 0.0;
            }

            break;
        }
    }

    // Rounding from the smallest unit up, carrying a whole larger unit.
    for index in (0..UNITS.len()).rev() {
        if counts[index] == 0.0 {
            continue;
        }

        // `Math.round`: a half rounds up, which for a value that is not negative is `round`.
        let rounded = counts[index].round();

        counts[index] = rounded;

        if index == 0 {
            break;
        }

        let carried = (rounded * UNITS[index].1 / UNITS[index - 1].1).floor();

        if carried == 0.0 {
            break;
        }

        counts[index - 1] += carried;
        counts[index] = 0.0;
    }

    let pieces: Vec<String> = counts
        .iter()
        .zip(UNITS)
        .filter(|(count, _)| **count != 0.0)
        .take(LARGEST)
        .map(|(count, (name, _))| format!("{count}{name}"))
        .collect();

    if pieces.is_empty() {
        return "0 ms".to_owned();
    }

    pieces.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Printed by `formatMs` itself (`src/tui/pretty-time.ts`) for each value.
    #[test]
    fn durations_match_the_node_formatter() {
        for (milliseconds, expected) in [
            (0, "0 ms"),
            (1, "1 ms"),
            (999, "999 ms"),
            (1000, "1 s"),
            (1001, "1 s 1 ms"),
            (1499, "1 s 499 ms"),
            (1500, "1 s 500 ms"),
            (59_500, "59 s 500 ms"),
            (59_999, "59 s 999 ms"),
            (60_000, "1 m"),
            (60_499, "1 m 499 ms"),
            (60_500, "1 m 500 ms"),
            (61_000, "1 m 1 s"),
            (119_999, "2 m"),
            (3_599_999, "1 h"),
            (3_600_000, "1 h"),
            (3_600_500, "1 h 500 ms"),
            (3_659_999, "1 h 1 m"),
            (3_660_000, "1 h 1 m"),
            (172_800_005, "48 h 5 ms"),
        ] {
            assert_eq!(format_ms(milliseconds), expected, "{milliseconds}");
        }
    }
}
