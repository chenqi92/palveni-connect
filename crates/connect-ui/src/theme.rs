//! Colours, the gradient and the block-letter banner.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

pub const ACCENT: Color = Color::Rgb(217, 119, 87);
pub const TEXT: Color = Color::Rgb(226, 224, 220);
pub const MUTED: Color = Color::Rgb(132, 130, 142);
pub const DIM: Color = Color::Rgb(78, 77, 90);
pub const GOOD: Color = Color::Rgb(111, 207, 151);
pub const BAD: Color = Color::Rgb(239, 111, 108);
pub const WARN: Color = Color::Rgb(242, 196, 92);
pub const INFO: Color = Color::Rgb(123, 160, 232);
/// Key caps, pills and other raised surfaces.
pub const SURFACE: Color = Color::Rgb(40, 39, 50);
/// The selected row.
pub const SELECTED: Color = Color::Rgb(58, 42, 40);
pub const ON_ACCENT: Color = Color::Rgb(24, 20, 20);

/// Amber, terracotta, orchid, periwinkle.
const STOPS: [(u8, u8, u8); 4] = [
    (240, 163, 94),
    (217, 119, 87),
    (176, 106, 179),
    (123, 140, 222),
];

fn mix(a: u8, b: u8, num: i32, den: i32) -> u8 {
    let (a, b) = (i32::from(a), i32::from(b));
    u8::try_from((a + (b - a) * num / den.max(1)).clamp(0, 255)).unwrap_or(0)
}

/// The brand gradient at `position` of `length` (0 = left end).
pub fn gradient(position: usize, length: usize) -> Color {
    let length = i32::try_from(length.max(2) - 1).unwrap_or(1);
    let position = i32::try_from(position).unwrap_or(0).min(length);
    let segments = i32::try_from(STOPS.len() - 1).unwrap_or(1);
    // Scale to segments × length to stay in integers.
    let scaled = position * segments;
    let segment = usize::try_from((scaled / length).min(segments - 1)).unwrap_or(0);
    let within = scaled - i32::try_from(segment).unwrap_or(0) * length;
    let (a, b) = (STOPS[segment], STOPS[segment + 1]);
    Color::Rgb(
        mix(a.0, b.0, within, length),
        mix(a.1, b.1, within, length),
        mix(a.2, b.2, within, length),
    )
}

/// `text` painted with the gradient, one colour per character.
pub fn gradient_spans(text: &str, bold: bool) -> Vec<Span<'static>> {
    let chars: Vec<char> = text.chars().collect();
    let modifier = if bold {
        Modifier::BOLD
    } else {
        Modifier::empty()
    };
    chars
        .iter()
        .enumerate()
        .map(|(i, ch)| {
            Span::styled(
                ch.to_string(),
                Style::default()
                    .fg(gradient(i, chars.len()))
                    .add_modifier(modifier),
            )
        })
        .collect()
}

/// A 5-pixel-high bitmap font, drawn with half blocks into three rows.
fn glyph(letter: char) -> &'static [&'static str; 5] {
    match letter {
        'P' => &["###.", "#..#", "###.", "#...", "#..."],
        'A' => &[".##.", "#..#", "####", "#..#", "#..#"],
        'L' => &["#...", "#...", "#...", "#...", "####"],
        'V' => &["#...#", "#...#", ".#.#.", ".#.#.", "..#.."],
        'E' => &["####", "#...", "###.", "#...", "####"],
        'N' => &["#...#", "##..#", "#.#.#", "#..##", "#...#"],
        'I' => &["###", ".#.", ".#.", ".#.", "###"],
        'C' => &[".###", "#...", "#...", "#...", ".###"],
        'D' => &["###.", "#..#", "#..#", "#..#", "###."],
        'O' => &[".##.", "#..#", "#..#", "#..#", ".##."],
        'T' => &["#####", "..#..", "..#..", "..#..", "..#.."],
        // The rest of the alphabet and the digits, for codes.
        'B' => &["###.", "#..#", "###.", "#..#", "###."],
        'F' => &["####", "#...", "###.", "#...", "#..."],
        'G' => &[".###", "#...", "#.##", "#..#", ".###"],
        'H' => &["#..#", "#..#", "####", "#..#", "#..#"],
        'J' => &["..##", "...#", "...#", "#..#", ".##."],
        'K' => &["#..#", "#.#.", "##..", "#.#.", "#..#"],
        'M' => &["#...#", "##.##", "#.#.#", "#...#", "#...#"],
        'Q' => &[".##.", "#..#", "#..#", "#.##", ".###"],
        'R' => &["###.", "#..#", "###.", "#.#.", "#..#"],
        'S' => &[".###", "#...", ".##.", "...#", "###."],
        'U' => &["#..#", "#..#", "#..#", "#..#", ".##."],
        'W' => &["#...#", "#...#", "#.#.#", "##.##", "#...#"],
        'X' => &["#...#", ".#.#.", "..#..", ".#.#.", "#...#"],
        'Y' => &["#...#", ".#.#.", "..#..", "..#..", "..#.."],
        'Z' => &["####", "...#", ".##.", "#...", "####"],
        '0' => &[".##.", "#.##", "#..#", "##.#", ".##."],
        '1' => &[".#.", "##.", ".#.", ".#.", "###"],
        '2' => &["###.", "...#", ".##.", "#...", "####"],
        '3' => &["###.", "...#", ".##.", "...#", "###."],
        '4' => &["#..#", "#..#", "####", "...#", "...#"],
        '5' => &["####", "#...", "###.", "...#", "###."],
        '6' => &[".##.", "#...", "###.", "#..#", ".##."],
        '7' => &["####", "...#", "..#.", ".#..", ".#.."],
        '8' => &[".##.", "#..#", ".##.", "#..#", ".##."],
        '9' => &[".##.", "#..#", ".###", "...#", ".##."],
        '-' => &["...", "...", "###", "...", "..."],
        _ => &["...", "...", "...", "...", "..."],
    }
}

/// Pixel columns of `word`, one string per pixel row (5 rows).
fn rasterize(text: &str) -> Vec<String> {
    let mut rows = vec![String::new(); 5];
    for (index, letter) in text.chars().enumerate() {
        if letter == ' ' {
            for row in &mut rows {
                row.push_str("...");
            }
            continue;
        }
        if index > 0 {
            for row in &mut rows {
                row.push('.');
            }
        }
        for (row, pattern) in rows.iter_mut().zip(glyph(letter).iter()) {
            row.push_str(pattern);
        }
    }
    rows
}

/// Columns the banner takes.
pub fn banner_width(text: &str) -> usize {
    rasterize(text).first().map_or(0, |row| row.chars().count())
}

/// Three terminal rows of block letters with the gradient across them.
pub fn banner(text: &str) -> Vec<Line<'static>> {
    let pixels: Vec<Vec<bool>> = rasterize(text)
        .iter()
        .map(|row| row.chars().map(|c| c == '#').collect())
        .collect();
    let width = pixels.first().map_or(0, Vec::len);
    let lit = |row: usize, column: usize| {
        pixels
            .get(row)
            .and_then(|r| r.get(column))
            .copied()
            .unwrap_or(false)
    };
    (0..3)
        .map(|line| {
            let spans = (0..width)
                .map(|column| {
                    let top = lit(line * 2, column);
                    let bottom = lit(line * 2 + 1, column);
                    let symbol = match (top, bottom) {
                        (true, true) => "█",
                        (true, false) => "▀",
                        (false, true) => "▄",
                        (false, false) => " ",
                    };
                    Span::styled(symbol, Style::default().fg(gradient(column, width)))
                })
                .collect::<Vec<_>>();
            Line::from(spans)
        })
        .collect()
}

/// A coloured dot and label: `● online`.
pub fn pill(label: impl Into<String>, color: Color) -> Vec<Span<'static>> {
    vec![
        Span::styled("● ", Style::default().fg(color)),
        Span::styled(label.into(), Style::default().fg(color)),
    ]
}

/// A key cap for the hint bar: ` q `.
pub fn key(caption: &str) -> Span<'static> {
    Span::styled(
        format!(" {caption} "),
        Style::default()
            .fg(ACCENT)
            .bg(SURFACE)
            .add_modifier(Modifier::BOLD),
    )
}

/// A bar of `width` cells, `filled` of `total` in `color`.
pub fn meter(filled: u64, total: u64, width: usize, color: Color) -> Vec<Span<'static>> {
    let cells = u64::try_from(width).unwrap_or(0);
    let lit = (filled.min(total) * cells + total / 2)
        .checked_div(total)
        .map_or(0, |lit| usize::try_from(lit).unwrap_or(0));
    vec![
        Span::styled("━".repeat(lit), Style::default().fg(color)),
        Span::styled(
            "━".repeat(width.saturating_sub(lit)),
            Style::default().fg(DIM),
        ),
    ]
}
