//! Renders a terminal buffer as an SVG picture of a terminal window, for
//! documentation. Every cell is placed by its column, so the picture keeps
//! its alignment whatever font the viewer has; block and box-drawing
//! characters are drawn as shapes so frames and the banner stay crisp.

use std::fmt::Write as _;

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use ratatui::text::Span;

const CELL_W: f64 = 9.0;
const CELL_H: f64 = 20.0;
const FONT_SIZE: f64 = 14.5;
const MARGIN: f64 = 18.0;
const TITLE_BAR: f64 = 34.0;
const WINDOW_BG: &str = "#141419";
const TITLE_BG: &str = "#1c1c24";
const DEFAULT_FG: &str = "#e2e0dc";

fn hex(color: Color) -> Option<String> {
    match color {
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        Color::Black => Some("#000000".into()),
        Color::White => Some("#ffffff".into()),
        Color::Gray => Some("#c0c0c0".into()),
        Color::DarkGray => Some("#808080".into()),
        Color::Red | Color::LightRed => Some("#ef6f6c".into()),
        Color::Green | Color::LightGreen => Some("#6fcf97".into()),
        Color::Yellow | Color::LightYellow => Some("#f2c45c".into()),
        Color::Blue | Color::LightBlue => Some("#7ba0e8".into()),
        _ => None,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Draws one cell as a shape when it is a block or box-drawing character.
fn shape(svg: &mut String, symbol: &str, x: f64, y: f64, fill: &str) -> bool {
    let (w, h) = (CELL_W, CELL_H);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let stroke = |svg: &mut String, d: String| {
        let _ = write!(
            svg,
            r#"<path d="{d}" fill="none" stroke="{fill}" stroke-width="1.2"/>"#
        );
    };
    match symbol {
        "█" => {
            let _ = write!(
                svg,
                r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" fill="{fill}"/>"#
            );
        }
        "▀" => {
            let _ = write!(
                svg,
                r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{:.1}" fill="{fill}"/>"#,
                h / 2.0
            );
        }
        "▄" => {
            let _ = write!(
                svg,
                r#"<rect x="{x:.1}" y="{cy:.1}" width="{w:.1}" height="{:.1}" fill="{fill}"/>"#,
                h / 2.0
            );
        }
        "▍" | "▌" => {
            let _ = write!(
                svg,
                r#"<rect x="{x:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="1" fill="{fill}"/>"#,
                y + 2.0,
                w * 0.35,
                h - 4.0
            );
        }
        "─" => stroke(svg, format!("M{x:.1} {cy:.1}H{:.1}", x + w)),
        "━" => {
            let _ = write!(
                svg,
                r#"<rect x="{x:.1}" y="{:.1}" width="{w:.1}" height="3" fill="{fill}"/>"#,
                cy - 1.5
            );
        }
        "│" => stroke(svg, format!("M{cx:.1} {y:.1}V{:.1}", y + h)),
        "╭" => stroke(
            svg,
            format!(
                "M{:.1} {cy:.1}H{:.1}Q{cx:.1} {cy:.1} {cx:.1} {:.1}V{:.1}",
                x + w,
                cx + 3.0,
                cy + 3.0,
                y + h
            ),
        ),
        "╮" => stroke(
            svg,
            format!(
                "M{x:.1} {cy:.1}H{:.1}Q{cx:.1} {cy:.1} {cx:.1} {:.1}V{:.1}",
                cx - 3.0,
                cy + 3.0,
                y + h
            ),
        ),
        "╰" => stroke(
            svg,
            format!(
                "M{cx:.1} {y:.1}V{:.1}Q{cx:.1} {cy:.1} {:.1} {cy:.1}H{:.1}",
                cy - 3.0,
                cx + 3.0,
                x + w
            ),
        ),
        "╯" => stroke(
            svg,
            format!(
                "M{cx:.1} {y:.1}V{:.1}Q{cx:.1} {cy:.1} {:.1} {cy:.1}H{x:.1}",
                cy - 3.0,
                cx - 3.0
            ),
        ),
        "●" => {
            let _ = write!(
                svg,
                r#"<circle cx="{cx:.1}" cy="{cy:.1}" r="3.6" fill="{fill}"/>"#
            );
        }
        "○" => {
            let _ = write!(
                svg,
                r#"<circle cx="{cx:.1}" cy="{cy:.1}" r="3.2" fill="none" stroke="{fill}" stroke-width="1.2"/>"#
            );
        }
        "◆" => {
            let _ = write!(
                svg,
                r#"<path d="M{cx:.1} {:.1}L{:.1} {cy:.1}L{cx:.1} {:.1}L{:.1} {cy:.1}Z" fill="{fill}"/>"#,
                cy - 4.5,
                cx + 4.5,
                cy + 4.5,
                cx - 4.5
            );
        }
        _ => return false,
    }
    true
}

fn is_shape(symbol: &str) -> bool {
    matches!(
        symbol,
        "█" | "▀"
            | "▄"
            | "▍"
            | "▌"
            | "─"
            | "━"
            | "│"
            | "╭"
            | "╮"
            | "╰"
            | "╯"
            | "●"
            | "○"
            | "◆"
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Backgrounds,
    Foreground,
}

/// Consecutive cells drawn as one element: background rectangles of one
/// colour, or words of one style.
#[derive(Default)]
struct Runs {
    start: u16,
    cells: u16,
    text: String,
    color: String,
    bold: bool,
}

impl Runs {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        svg: &mut String,
        y: f64,
        column: u16,
        cells: u16,
        text: &str,
        color: &str,
        bold: bool,
    ) {
        let continues = self.cells > 0
            && self.start + self.cells == column
            && self.color == color
            && self.bold == bold;
        if !continues {
            self.flush(svg, y);
            self.start = column;
            self.color = color.to_owned();
            self.bold = bold;
        }
        self.cells += cells;
        self.text.push_str(text);
    }

    fn flush(&mut self, svg: &mut String, y: f64) {
        if self.cells == 0 {
            return;
        }
        let x = MARGIN + f64::from(self.start) * CELL_W;
        let width = f64::from(self.cells) * CELL_W;
        if self.text.trim().is_empty() {
            let _ = write!(
                svg,
                r#"<rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{CELL_H}" fill="{}"/>"#,
                width + 0.4,
                self.color
            );
        } else {
            let weight = if self.bold {
                r#" font-weight="700""#
            } else {
                ""
            };
            let _ = write!(
                svg,
                r#"<text x="{x:.1}" y="{:.1}" fill="{}"{weight} textLength="{width:.1}" lengthAdjust="spacingAndGlyphs">{}</text>"#,
                y + CELL_H * 0.72,
                self.color,
                escape(&self.text)
            );
        }
        self.cells = 0;
        self.text.clear();
    }
}

/// An SVG of `buffer` inside a terminal window titled `title`.
pub fn buffer_to_svg(buffer: &Buffer, title: &str) -> String {
    let area = buffer.area;
    let width = f64::from(area.width) * CELL_W + MARGIN * 2.0;
    let height = f64::from(area.height) * CELL_H + MARGIN * 2.0 + TITLE_BAR;
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}">"#
    );
    let _ = write!(
        svg,
        r#"<defs><clipPath id="w"><rect width="{width:.0}" height="{height:.0}" rx="12"/></clipPath></defs><g clip-path="url(#w)"><rect width="{width:.0}" height="{height:.0}" fill="{WINDOW_BG}"/><rect width="{width:.0}" height="{TITLE_BAR}" fill="{TITLE_BG}"/>"#
    );
    for (i, color) in ["#ff5f57", "#febc2e", "#28c840"].iter().enumerate() {
        let cx = 22.0 + 20.0 * f64::from(u8::try_from(i).unwrap_or(0));
        let _ = write!(
            svg,
            r#"<circle cx="{cx:.1}" cy="17" r="6" fill="{color}"/>"#
        );
    }
    let _ = write!(
        svg,
        r##"<text x="{:.1}" y="22" fill="#8a8894" font-family="-apple-system, 'Segoe UI', Roboto, Helvetica, Arial, sans-serif" font-size="13" text-anchor="middle">{}</text>"##,
        width / 2.0,
        escape(title)
    );
    let _ = write!(
        svg,
        r#"<g font-family="ui-monospace, SFMono-Regular, Menlo, Consolas, 'Liberation Mono', 'Noto Sans Mono CJK SC', 'PingFang SC', monospace" font-size="{FONT_SIZE}" xml:space="preserve">"#
    );
    let top = MARGIN + TITLE_BAR;
    for row in 0..area.height {
        let y = top + f64::from(row) * CELL_H;
        // Backgrounds first, so the text and shapes of the row go on top.
        for pass in [Pass::Backgrounds, Pass::Foreground] {
            let mut runs = Runs::default();
            let mut covered = 0usize;
            for column in 0..area.width {
                if covered > 0 {
                    covered -= 1;
                    continue;
                }
                let cell = &buffer[(area.x + column, area.y + row)];
                let symbol = cell.symbol();
                let cells = Span::raw(symbol).width().max(1);
                covered = cells - 1;
                let cells = u16::try_from(cells).unwrap_or(1);
                if pass == Pass::Backgrounds {
                    match hex(cell.bg) {
                        Some(bg) => runs.push(&mut svg, y, column, cells, " ", &bg, false),
                        None => runs.flush(&mut svg, y),
                    }
                    continue;
                }
                let fg = hex(cell.fg).unwrap_or_else(|| DEFAULT_FG.to_owned());
                let bold = cell.modifier.contains(Modifier::BOLD);
                let x = MARGIN + f64::from(column) * CELL_W;
                if symbol.trim().is_empty() {
                    runs.flush(&mut svg, y);
                } else if cells > 1 {
                    // Wide characters get their own element, so a font whose
                    // wide glyphs are not exactly two cells cannot shift the rest.
                    runs.flush(&mut svg, y);
                    runs.push(&mut svg, y, column, cells, symbol, &fg, bold);
                    runs.flush(&mut svg, y);
                } else if is_shape(symbol) {
                    runs.flush(&mut svg, y);
                    shape(&mut svg, symbol, x, y, &fg);
                } else {
                    runs.push(&mut svg, y, column, cells, symbol, &fg, bold);
                }
            }
            runs.flush(&mut svg, y);
        }
    }
    svg.push_str("</g></g></svg>\n");
    svg
}
