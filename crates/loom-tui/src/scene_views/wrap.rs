//! Width fitting for thread lines.
//!
//! Ratatui's own paragraph wrapping knows nothing about our layout, so it
//! drops the committed/provisional rail (`│ ` / `┊ `) on every continuation
//! line and strands the tail of right-aligned rows (`… 7579` / `ms`).
//! Fitting lines here keeps the rail on every row and squeezes the gap of a
//! right-aligned row before resorting to a wrap.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::theme;

/// Display width of one character.
fn cell_width(ch: char) -> usize {
    Span::raw(ch.to_string()).width()
}

/// The rail span at the start of a thread line, if it has one: a two-cell
/// span in the thread or dotted colour.
fn rail<'l, 'a>(line: &'l Line<'a>) -> Option<&'l Span<'a>> {
    let first = line.spans.first()?;
    let colour = first.style.fg?;
    let is_rail = (colour == theme::THREAD || colour == theme::DOTTED)
        && first.content.chars().count() == 2
        && first.content.ends_with(' ');
    is_rail.then_some(first)
}

/// Shrinks the widest run of spaces (a right-alignment gap) so the line fits.
fn squeeze_gap(line: &mut Line<'_>, width: usize) -> bool {
    let excess = line.width().saturating_sub(width);
    if excess == 0 {
        return true;
    }
    let widest = line
        .spans
        .iter()
        .enumerate()
        .filter(|(_, span)| span.content.len() >= 2 && span.content.chars().all(|ch| ch == ' '))
        .max_by_key(|(_, span)| span.content.len())
        .map(|(index, span)| (index, span.content.len()));
    match widest {
        Some((index, len)) if len > excess => {
            line.spans[index].content = " ".repeat(len - excess).into();
            true
        }
        _ => false,
    }
}

/// Greedy word wrap of a styled run into rows of at most `width` cells.
fn wrap_run(chars: &[(char, Style)], width: usize) -> Vec<Vec<(char, Style)>> {
    let width = width.max(1);
    let mut rows: Vec<Vec<(char, Style)>> = Vec::new();
    let mut current: Vec<(char, Style)> = Vec::new();
    let mut used = 0;
    let mut index = 0;
    while index < chars.len() {
        // One token: a run of spaces, or a run of non-spaces.
        let is_space = chars[index].0 == ' ';
        let mut end = index;
        while end < chars.len() && (chars[end].0 == ' ') == is_space {
            end += 1;
        }
        let token = &chars[index..end];
        let token_width: usize = token.iter().map(|(ch, _)| cell_width(*ch)).sum();
        if used + token_width <= width {
            current.extend_from_slice(token);
            used += token_width;
        } else if is_space {
            // A space run that does not fit is the break itself.
            rows.push(std::mem::take(&mut current));
            used = 0;
        } else if token_width <= width {
            // Move the whole word down, dropping the space left behind.
            while current.last().is_some_and(|(ch, _)| *ch == ' ') {
                current.pop();
            }
            rows.push(std::mem::replace(&mut current, token.to_vec()));
            used = token_width;
        } else {
            // A word wider than the row: hard split.
            for &(ch, style) in token {
                let w = cell_width(ch);
                if used + w > width {
                    rows.push(std::mem::take(&mut current));
                    used = 0;
                }
                current.push((ch, style));
                used += w;
            }
        }
        index = end;
    }
    rows.push(current);
    rows
}

fn spans_from(row: &[(char, Style)]) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut text = String::new();
    let mut style = None;
    for &(ch, next) in row {
        if style.is_some_and(|current| current != next) {
            spans.push(Span::styled(
                std::mem::take(&mut text),
                style.unwrap_or_default(),
            ));
        }
        style = Some(next);
        text.push(ch);
    }
    if let Some(style) = style {
        spans.push(Span::styled(text, style));
    }
    spans
}

/// Fits one line to `width`: unchanged when it fits, squeezed when a gap can
/// absorb the overflow, otherwise wrapped with the rail repeated.
fn fit_line<'a>(line: &Line<'a>, width: usize, out: &mut Vec<Line<'a>>) {
    if line.width() <= width {
        out.push(line.clone());
        return;
    }
    let mut squeezed = line.clone();
    if squeeze_gap(&mut squeezed, width) {
        out.push(squeezed);
        return;
    }
    let gutter = rail(line).cloned();
    // A rail only helps while there is real room beside it.
    let gutter = gutter.filter(|rail| width > rail.width() + 4);
    let skip = usize::from(gutter.is_some());
    let room = width - gutter.as_ref().map_or(0, Span::width);
    let flat: Vec<(char, Style)> = line
        .spans
        .iter()
        .skip(skip)
        .flat_map(|span| {
            let style = line.style.patch(span.style);
            span.content.chars().map(move |ch| (ch, style))
        })
        .collect();
    for row in wrap_run(&flat, room) {
        let mut spans = Vec::new();
        if let Some(rail) = &gutter {
            spans.push(rail.clone());
        }
        spans.extend(spans_from(&row));
        out.push(Line::from(spans));
    }
}

/// Fits every line to `width`. Also returns, per input line, how many
/// output rows exist through that line, so callers can anchor on a line.
pub(super) fn fit_lines<'a>(lines: &[Line<'a>], width: usize) -> (Vec<Line<'a>>, Vec<usize>) {
    let mut out = Vec::with_capacity(lines.len());
    let mut ends = Vec::with_capacity(lines.len());
    for line in lines {
        fit_line(line, width.max(1), &mut out);
        ends.push(out.len());
    }
    (out, ends)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;

    fn rail_span() -> Span<'static> {
        Span::styled("│ ", Style::default().fg(theme::THREAD))
    }

    fn text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn continuation_rows_keep_the_rail() {
        let line = Line::from(vec![
            rail_span(),
            Span::raw("alpha beta gamma delta epsilon zeta"),
        ]);
        let (rows, ends) = fit_lines(&[line], 16);
        assert!(rows.len() >= 3, "{rows:?}");
        assert!(
            rows.iter().all(|row| text(row).starts_with("│ ")),
            "{rows:?}"
        );
        assert!(rows.iter().all(|row| row.width() <= 16), "{rows:?}");
        assert_eq!(ends, vec![rows.len()]);
        let joined: Vec<String> = rows
            .iter()
            .map(|row| text(row).chars().skip(2).collect())
            .collect();
        assert_eq!(
            joined.join(" ").split_whitespace().count(),
            6,
            "no word lost"
        );
    }

    #[test]
    fn a_right_aligned_row_squeezes_its_gap_instead_of_wrapping() {
        let line = Line::from(vec![
            rail_span(),
            Span::raw("write_file hello.txt"),
            Span::raw(" ".repeat(10)),
            Span::raw("wrote 3 bytes  7579 ms"),
        ]);
        let width = line.width() - 3;
        let (rows, _) = fit_lines(&[line], width);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(text(&rows[0]).ends_with("7579 ms"));
        assert_eq!(rows[0].width(), width);
    }

    #[test]
    fn short_lines_are_untouched_and_overlong_words_hard_split() {
        let short = Line::from("fits");
        let long = Line::from(Span::raw("x".repeat(25)));
        let (rows, ends) = fit_lines(&[short.clone(), long], 10);
        assert_eq!(text(&rows[0]), "fits");
        assert_eq!(rows.len(), 4);
        assert_eq!(ends, vec![1, 4]);
    }
}
