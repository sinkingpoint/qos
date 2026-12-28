use crate::{font::Font, geometry::Rect};

pub struct Canvas<'a> {
	pub width: i32,
	pub height: i32,
	stride: i32,
	pixels: &'a mut [u32],
	x_offset: i32,
	y_offset: i32,
	damage: &'a mut Vec<Rect>,
}

impl<'a> Canvas<'a> {
	pub fn new(
		pixels: &'a mut [u32],
		width: i32,
		height: i32,
		stride: i32,
		x_offset: i32,
		y_offset: i32,
		damage: &'a mut Vec<Rect>,
	) -> Self {
		Self {
			width,
			height,
			pixels,
			stride,
			x_offset,
			y_offset,
			damage,
		}
	}

	pub fn fill(&mut self, color: Color) {
		for row in 0..self.height {
			let start = (row * self.stride) as usize;
			for col in 0..self.width as usize {
				self.pixels[start + col] = color.as_raw();
			}
		}
		self.record_damage(Rect::new(0, 0, self.width, self.height));
	}

	// Fills the given rect with the given color.
	pub fn fill_rect(&mut self, r: Rect, color: Color) {
		// Clip once, so the pixels we draw and the damage we record are the same rect.
		let Some(r) = r.intersection(&self.bounds()) else {
			return;
		};

		for j in r.y..r.y + r.height {
			let start = (j * self.stride) as usize;
			for i in r.x..r.x + r.width {
				self.pixels[start + i as usize] = color.as_raw();
			}
		}
		self.record_damage(r);
	}

	pub fn fill_rounded_rectangle(&mut self, r: Rect, radius: u32, color: Color) {
		let shortest_side = r.height.min(r.width) as u32;
		let radius = radius.min(shortest_side / 2);

		// The corners are worked out from the full rect, but we only touch the part that's on the canvas.
		let Some(clipped) = r.intersection(&self.bounds()) else {
			return;
		};

		for j in clipped.y..clipped.y + clipped.height {
			let start = (j * self.stride) as usize;
			let inset = if radius > 0 {
				let offset = (j - r.y) as u32;
				let dy = if offset < radius {
					radius - offset
				} else {
					offset.saturating_sub((r.height as u32) - 1 - radius)
				};

				let limit = radius * radius + radius - 1 - dy * dy;
				let dx = (limit as f64).sqrt() as u32;
				radius - dx
			} else {
				0
			};

			for i in clipped.x..clipped.x + clipped.width {
				if (i - r.x) as u32 >= inset && i - r.x < ((r.width as u32 - inset) as i32) {
					self.pixels[start + i as usize] = color.as_raw();
				}
			}
		}
		self.record_damage(r);
	}

	// The area of this canvas, in its own coordinates.
	pub fn bounds(&self) -> Rect {
		Rect::new(0, 0, self.width, self.height)
	}

	pub fn set_pixel(&mut self, x: i32, y: i32, color: Color) {
		if x >= 0 && x < self.width && y >= 0 && y < self.height {
			(*self.pixels)[(y * self.stride + x) as usize] = color.as_raw();
		}
	}

	pub fn pixel_at(&self, x: i32, y: i32) -> Option<Color> {
		if x >= 0 && x < self.width && y >= 0 && y < self.height {
			let val = (*self.pixels)[(y * self.stride + x) as usize];
			return Some(Color::from_raw(val));
		}
		None
	}

	// Draws text starting at x, with its baseline at y.
	pub fn draw_text(&mut self, font: &dyn Font, x: i32, y: i32, text: &str, color: Color) {
		let mut cursor_x = x;
		for ch in text.chars() {
			font.draw_glyph(self, cursor_x, y, ch, color);
			cursor_x += font.advance(ch);
		}

		self.record_damage(Rect::new(x, y - font.ascent(), cursor_x - x, font.line_height()));
	}

	// Returns a canvas covering `r` of this one, clipped to this canvas.
	pub fn sub(&mut self, r: Rect) -> Canvas<'_> {
		// A rect entirely outside this canvas gives an empty canvas, which nothing can be drawn on.
		let r = r.intersection(&self.bounds()).unwrap_or(Rect::new(0, 0, 0, 0));

		// Offset into the parent slice at (r.x, r.y). Rows are `stride` pixels apart in memory,
		// which is wider than `width` once this canvas is itself a sub-canvas.
		let offset = (r.y * self.stride + r.x) as usize;

		Canvas::new(
			&mut self.pixels[offset..],
			r.width,
			r.height,
			self.stride,
			r.x + self.x_offset,
			r.y + self.y_offset,
			self.damage,
		)
	}

	fn record_damage(&mut self, r: Rect) {
		// Check whether we can merge this new rect into an existing one, or if we can extend an existing one
		let Some(new_rect) = Rect::new(r.x + self.x_offset, r.y + self.y_offset, r.width, r.height)
			.intersection(&Rect::new(self.x_offset, self.y_offset, self.width, self.height))
		else {
			return;
		};

		let mut can_replace_index = None;
		for (i, existing_rect) in self.damage.iter().enumerate() {
			let (union, clean) = existing_rect.union(&new_rect);
			if clean {
				can_replace_index = Some((i, union));
				break;
			}
		}

		if let Some((i, union)) = can_replace_index {
			self.damage[i] = union;
		} else {
			self.damage.push(new_rect);
		}
	}
}

// An ARGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(u32);

impl Color {
	pub const BLACK: Self = Self::from_raw(0xFF000000);
	pub const WHITE: Self = Self::from_raw(0xFFFFFFFF);

	// Construct an opaque color from its red, green and blue parts.
	pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
		Self::argb(0xFF, r, g, b)
	}

	// Construct a new color, from the raw argb parts
	pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> Self {
		Self(((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32)
	}

	// Construct a new color, from a raw ARGB int
	pub const fn from_raw(u: u32) -> Self {
		Self(u)
	}

	// Get the Alpha component of the color
	pub const fn a(&self) -> u8 {
		((self.0 >> 24) & 0xFF) as u8
	}

	// Get the Red component of the color
	pub const fn r(&self) -> u8 {
		((self.0 >> 16) & 0xFF) as u8
	}

	// Get the Green component of the color
	pub const fn g(&self) -> u8 {
		((self.0 >> 8) & 0xFF) as u8
	}

	// Get the Blue component of the color
	pub const fn b(&self) -> u8 {
		(self.0 & 0xFF) as u8
	}

	pub const fn as_raw(&self) -> u32 {
		self.0
	}

	pub fn mix(&self, other: Color, proportion: f64) -> Color {
		let r = self.r() as f64 * proportion + other.r() as f64 * (1. - proportion);
		let g = self.g() as f64 * proportion + other.g() as f64 * (1. - proportion);
		let b = self.b() as f64 * proportion + other.b() as f64 * (1. - proportion);

		Color::rgb(r as u8, g as u8, b as u8)
	}
}
