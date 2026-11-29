//! The plain lines of `release status` and `release check`. Their handlers print through the toolbox `logger`, which cerebro
//! builds as `{ ...console, debug }` when no logger option is given (`vis` gives none): `logger.info` is `console.info` on
//! stdout and `logger.warn` is `console.warn` on stderr. No pail is involved (unlike `optimize`, which imports `pail` itself),
//! so no header, colour or wrapping depends on the colour variables, `COLUMNS` or `TERM`. The parity suites run Node in every
//! environment of `colour-environments.ts` and compare the bytes. The only inputs that change a line are `CEREBRO_OUTPUT_LEVEL`
//! (the level gate of `debug`, and a quiet level), which `output_settings_are_default` already hands to Node, and the flags
//! `--silent`, `--quiet` and `--verbose`, which the callers' flag parsers decline.
//!
//! A message is printed only when every character is one the suites cover: printable ASCII except `%` (`console` reads a
//! format directive in the first argument), the arrow, the em dash and the check mark the handlers and the plan's warnings use. Any other
//! character, a control character or a `%` is a hand-over, and so is a line break inside a message.

/// One line as the logger writes it, or `Err` when the message holds a character this port does not reproduce.
pub(crate) fn line(message: &str) -> Result<String, String> {
    let printable =
        |character: char| matches!(character, ' '..='~' | '\u{2192}' | '\u{2014}' | '\u{2713}') && character != '%';

    if message.chars().all(printable) {
        Ok(format!("{message}\n"))
    } else {
        Err("a message with a character the plain logger output is not proved for".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::line;

    #[test]
    fn a_message_is_the_text_and_a_line_break() {
        assert_eq!(line("1 package(s) pending release:").unwrap(), "1 package(s) pending release:\n");
        assert_eq!(line("").unwrap(), "\n");
        assert_eq!(line("    a: 1.0.0 \u{2192} 2.0.0 [dep-bump]").unwrap(), "    a: 1.0.0 \u{2192} 2.0.0 [dep-bump]\n");
        assert_eq!(line("3 change file(s) present. \u{2713}").unwrap(), "3 change file(s) present. \u{2713}\n");
    }

    #[test]
    fn other_characters_are_left_to_node() {
        for declined in ["caf\u{e9}", "a%sb", "a\nb", "tab\there", "bell\u{7}", "\u{1b}[31m", "ok \u{2026}"] {
            assert!(line(declined).is_err(), "{declined:?}");
        }
    }
}
