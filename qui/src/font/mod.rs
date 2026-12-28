use crate::canvas::{Canvas, Color};

mod bdf;
mod opentype;
mod raster;
pub use bdf::BdfFont;
pub use opentype::{OpenTypeFont, SizedOpenTypeFont};

pub trait Font {
	/// Returns (width, height) of a rendered glyph in pixels
	fn glyph_size(&self, ch: char) -> (i32, i32);

	/// Renders a glyph in the given color, with its origin at x and its baseline at y
	fn draw_glyph(&self, canvas: &mut Canvas, x: i32, y: i32, ch: char, color: Color);

	/// Horizontal advance after drawing ch (usually glyph_width + kerning)
	fn advance(&self, ch: char) -> i32;

	/// Line height — vertical advance between baselines
	fn line_height(&self) -> i32;

	/// Pixels from the top of a line to its baseline. Add this to a line's top to get the y for draw_glyph.
	fn ascent(&self) -> i32;

	fn measure_text(&self, text: &str) -> (i32, i32) {
		let width = text.chars().map(|ch| self.advance(ch)).sum();
		let height = self.line_height();
		(width, height)
	}
}

pub enum FontError {
	UnsupportedCharacter(char),
}
