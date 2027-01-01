//! A small drawing surface, so that sprites can move and overlap.

use super::Style;

pub const WIDTH: usize = 40;

/// Fills the second column of a wide character.
const REST: char = '\0';

/// How many columns a character takes. Only the Chinese ones here take two.
pub fn columns(c: char) -> usize {
    match c {
        '\u{2e80}'..='\u{9fff}' => 2,
        _ => 1,
    }
}

pub struct Canvas<const H: usize> {
    cells: [[(char, &'static str); WIDTH]; H],
}

impl<const H: usize> Canvas<H> {
    pub fn new() -> Self {
        Canvas {
            cells: [[(' ', ""); WIDTH]; H],
        }
    }

    /// Writes text from a column and row. Anything outside is cut off.
    pub fn put(&mut self, x: i32, y: i32, text: &str, code: &'static str) {
        let Some(row) = usize::try_from(y).ok().and_then(|y| self.cells.get_mut(y)) else {
            return;
        };
        let mut x = x;
        for c in text.chars() {
            let columns = columns(c) as i32;
            if x >= 0 && x + columns <= WIDTH as i32 {
                let at = x as usize;
                for at in at..at + columns as usize {
                    // Half of a wide character cannot stay.
                    if row[at].0 == REST {
                        row[at - 1].0 = ' ';
                    }
                    if row.get(at + 1).is_some_and(|next| next.0 == REST) {
                        row[at + 1].0 = ' ';
                    }
                    row[at] = (REST, code);
                }
                row[at] = (c, code);
            }
            x += columns;
        }
    }

    pub fn is_empty(&self, x: usize, y: usize) -> bool {
        self.around(x, y).all(|c| c == ' ')
    }

    /// Scatters a few marks over the empty cells, in new places each frame.
    pub fn sparkle(&mut self, frame: usize, count: usize, style: Style) {
        const CODES: [&str; 4] = ["1;33", "1;36", "1;35", "1;32"];
        let marks = style.pick(['★', '·', '+', '·'], ['*', '.', '+', '.']);
        let mut n = frame as u32 * 7_919 + 1;
        for i in 0..count {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (x, y) = ((n >> 8) as usize % WIDTH, (n >> 20) as usize % H);
            if self.is_empty(x, y) {
                self.cells[y][x] = (marks[i % 4], CODES[(i + frame) % 4]);
            }
        }
    }

    /// The cell and its neighbours on the row, so marks never touch the art.
    fn around(&self, x: usize, y: usize) -> impl Iterator<Item = char> + '_ {
        (x.saturating_sub(1)..=(x + 1).min(WIDTH - 1)).map(move |x| self.cells[y][x].0)
    }

    pub fn lines(&self, style: Style) -> Vec<String> {
        self.cells
            .iter()
            .map(|row| {
                let end = row.iter().rposition(|c| c.0 != ' ').map_or(0, |i| i + 1);
                let mut line = String::new();
                for run in row[..end].chunk_by(|a, b| a.1 == b.1) {
                    let text: String = run.iter().map(|c| c.0).filter(|c| *c != REST).collect();
                    line.push_str(&match run[0].1 {
                        "" => text,
                        code => style.paint(&text, code),
                    });
                }
                line
            })
            .collect()
    }
}
