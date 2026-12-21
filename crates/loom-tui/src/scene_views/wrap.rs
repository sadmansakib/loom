//! Width fitting for thread lines.
//!
//! Ratatui's own paragraph wrapping knows nothing about our layout, so it
//! drops the committed/provisional rail (`│ ` / `┊ `) on every continuation
//! line and strands the tail of right-aligned rows (`… 7579` / `ms`).
//! Fitting lines here keeps the rail on every row and squeezes the gap or
//! rule of a right-aligned row before resorting to a wrap.
//!
//! The thread can hold thousands of lines and is redrawn on every key, so the
//! work is split: [`measure`] only counts rows (cheap, all lines), and
//! [`window`] builds styled rows for the few lines actually on screen.

use std::ops::Range;

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::theme;

/// Display width of one character.
fn cell_width(ch: char) -> usize {
    if ch.is_ascii() {
        // Printable ASCII is one cell; control characters never reach here.
        1
    } else {
        let mut buffer = [0_u8; 4];
        Span::raw(&*ch.encode_utf8(&mut buffer)).width()
    }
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

/// A span that is only filler: blanks, or a rule of box-drawing dashes
/// framed by blanks.
fn is_filler(content: &str) -> bool {
    content.chars().count() >= 2
        && content
            .chars()
            .all(|ch| matches!(ch, ' ' | '─' | '━' | '┈'))
}

/// The widest filler span, when it is wide enough to absorb `excess` cells.
fn squeezable(line: &Line<'_>, excess: usize) -> Option<(usize, usize)> {
    line.spans
        .iter()
        .enumerate()
        .filter(|(_, span)| is_filler(&span.content))
        .map(|(index, span)| (index, span.content.chars().count()))
        .max_by_key(|(_, len)| *len)
        .filter(|(_, len)| *len > excess)
}

/// Shrinks the widest filler run (a right-alignment gap or a heading rule) so
/// the line fits.
fn squeeze_gap(line: &mut Line<'_>, excess: usize) {
    let Some((index, len)) = squeezable(line, excess) else {
        return;
    };
    let content = line.spans[index].content.to_string();
    // Drop `excess` cells from the middle, keeping any framing blanks.
    let lead = usize::from(content.starts_with(' ') && len > 2);
    let trail = usize::from(content.ends_with(' ') && len > 2);
    let mut chars: Vec<char> = content.chars().collect();
    let to = chars.len() - trail;
    let keep = (to - lead).saturating_sub(excess);
    chars.drain(lead + keep..to);
    line.spans[index].content = chars.into_iter().collect::<String>().into();
}

/// Greedy word wrap of plain characters into row ranges of at most `width`
/// cells. Trailing blanks left behind by a moved word are trimmed.
fn break_rows(chars: &[char], width: usize) -> Vec<Range<usize>> {
    let width = width.max(1);
    let mut rows: Vec<Range<usize>> = Vec::new();
    let (mut start, mut end, mut used) = (0, 0, 0);
    let mut index = 0;
    while index < chars.len() {
        // One token: a run of spaces, or a run of non-spaces.
        let is_space = chars[index] == ' ';
        let mut stop = index;
        let mut token_width = 0;
        while stop < chars.len() && (chars[stop] == ' ') == is_space {
            token_width += cell_width(chars[stop]);
            stop += 1;
        }
        if used + token_width <= width {
            if used == 0 {
                start = index;
            }
            end = stop;
            used += token_width;
        } else if is_space {
            // A space run that does not fit is the break itself.
            rows.push(start..end);
            (start, end, used) = (stop, stop, 0);
        } else if token_width <= width {
            // Move the whole word down, dropping the blanks left behind.
            while end > start && chars[end - 1] == ' ' {
                end -= 1;
            }
            rows.push(start..end);
            (start, end, used) = (index, stop, token_width);
        } else {
            // A word wider than the row: hard split.
            for (offset, ch) in chars[index..stop].iter().enumerate() {
                let w = cell_width(*ch);
                if used + w > width {
                    rows.push(start..end);
                    (start, used) = (index + offset, 0);
                }
                if used == 0 {
                    start = index + offset;
                }
                end = index + offset + 1;
                used += w;
            }
        }
        index = stop;
    }
    rows.push(start..end);
    rows
}

/// How a line that overflows `width` is laid out when it has to wrap.
struct Wrapped {
    /// The rail repeated on every row, when there is room beside it.
    gutter: Option<usize>,
    /// Columns left for text.
    room: usize,
}

fn wrap_plan(line: &Line<'_>, width: usize) -> Wrapped {
    // A rail only helps while there is real room beside it.
    let gutter = rail(line).filter(|rail| width > rail.width() + 4);
    Wrapped {
        room: width - gutter.map_or(0, Span::width),
        gutter: gutter.map(|_| 1),
    }
}

fn text_chars(line: &Line<'_>, skip: usize) -> Vec<char> {
    line.spans
        .iter()
        .skip(skip)
        .flat_map(|span| span.content.chars())
        .collect()
}

/// Rows `line` takes at `width`.
fn row_count(line: &Line<'_>, width: usize) -> usize {
    let natural = line.width();
    if natural <= width {
        return 1;
    }
    if squeezable(line, natural - width).is_some() {
        return 1;
    }
    let plan = wrap_plan(line, width);
    break_rows(&text_chars(line, plan.gutter.unwrap_or(0)), plan.room).len()
}

/// Cumulative row counts: entry `i` is the rows used by lines `0..=i`.
pub(super) fn measure(lines: &[Line<'_>], width: usize) -> Vec<usize> {
    let width = width.max(1);
    let mut total = 0;
    lines
        .iter()
        .map(|line| {
            total += row_count(line, width);
            total
        })
        .collect()
}

/// Whether the lines take more than `limit` rows at `width`; stops counting
/// as soon as the answer is known.
pub(super) fn exceeds(lines: &[Line<'_>], width: usize, limit: usize) -> bool {
    let width = width.max(1);
    let mut total = 0;
    for line in lines {
        total += row_count(line, width);
        if total > limit {
            return true;
        }
    }
    false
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

/// Appends the rows of one line, fitted to `width`.
fn fit_line<'a>(line: &Line<'a>, width: usize, out: &mut Vec<Line<'a>>) {
    let natural = line.width();
    if natural <= width {
        out.push(line.clone());
        return;
    }
    if squeezable(line, natural - width).is_some() {
        let mut squeezed = line.clone();
        squeeze_gap(&mut squeezed, natural - width);
        out.push(squeezed);
        return;
    }
    let plan = wrap_plan(line, width);
    let skip = plan.gutter.unwrap_or(0);
    let flat: Vec<(char, Style)> = line
        .spans
        .iter()
        .skip(skip)
        .flat_map(|span| {
            let style = line.style.patch(span.style);
            span.content.chars().map(move |ch| (ch, style))
        })
        .collect();
    let letters: Vec<char> = flat.iter().map(|(ch, _)| *ch).collect();
    for range in break_rows(&letters, plan.room) {
        let mut spans = Vec::new();
        if plan.gutter.is_some() {
            spans.push(line.spans[0].clone());
        }
        spans.extend(spans_from(&flat[range]));
        out.push(Line::from(spans));
    }
}

/// Builds the rows `first..first + count` of the fitted thread, given the
/// cumulative counts from [`measure`] at the same width. Also returns how many
/// leading rows of the result sit above `first` (the first line may start
/// earlier).
pub(super) fn window<'a>(
    lines: &[Line<'a>],
    ends: &[usize],
    width: usize,
    first: usize,
    count: usize,
) -> (Vec<Line<'a>>, usize) {
    let width = width.max(1);
    let start_line = ends.partition_point(|end| *end <= first);
    let rows_before = if start_line == 0 {
        0
    } else {
        ends[start_line - 1]
    };
    let skip = first.saturating_sub(rows_before);
    let mut out = Vec::new();
    let mut line = start_line;
    while line < lines.len() && out.len() < skip + count {
        fit_line(&lines[line], width, &mut out);
        line += 1;
    }
    (out, skip)
}

/// Fits every line to `width` (test helper: the whole fitted thread).
#[cfg(test)]
fn fit_lines<'a>(lines: &[Line<'a>], width: usize) -> (Vec<Line<'a>>, Vec<usize>) {
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        fit_line(line, width.max(1), &mut out);
    }
    (out, measure(lines, width))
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
    fn a_turn_heading_rule_shrinks_so_its_label_stays_on_the_row() {
        let line = Line::from(vec![
            rail_span(),
            Span::raw("● turn 22"),
            Span::raw(format!(" {} ", "─".repeat(30))),
            Span::raw("1.2K in · 40 out · 12 s"),
        ]);
        let width = line.width() - 4;
        let (rows, _) = fit_lines(&[line], width);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(text(&rows[0]).ends_with("12 s"));
        assert_eq!(rows[0].width(), width);
    }

    #[test]
    fn a_window_equals_the_same_slice_of_the_fully_fitted_thread() {
        let lines: Vec<Line<'static>> = (0..40)
            .map(|i| {
                Line::from(vec![
                    rail_span(),
                    Span::raw(format!("row {i} {}", "word ".repeat(i % 9 * 4))),
                ])
            })
            .collect();
        let (full, _) = fit_lines(&lines, 30);
        let ends = measure(&lines, 30);
        assert_eq!(*ends.last().unwrap(), full.len());
        for (first, count) in [(0, 5), (7, 12), (full.len() - 6, 6), (33, 40)] {
            let (rows, skip) = window(&lines, &ends, 30, first, count);
            let got: Vec<String> = rows.iter().skip(skip).take(count).map(text).collect();
            let want: Vec<String> = full.iter().skip(first).take(count).map(text).collect();
            assert_eq!(got, want, "window {first}+{count}");
        }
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
