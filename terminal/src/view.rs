use std::{
	io::{self, Cursor},
	sync::{Arc, Mutex},
	time::{Duration, Instant},
};

use escapes::{ANSIEscapeSequence, AnsiParserError};
use qui::{
	Color, Rect, ScrollTarget, Widget,
	font::{BdfFont, Font},
};

use crate::UTF8Decoder;

#[derive(Debug, Clone)]
struct Cell {
	ch: char,
	fg_color: Color,
	bg_color: Color,
}

impl Cell {
	fn blank() -> Self {
		Self {
			ch: ' ',
			fg_color: Color::WHITE,
			bg_color: Color::BLACK,
		}
	}
}

const CURSOR_BLINK_MILLIS: u128 = 500;

pub struct TerminalState {
	decoder: UTF8Decoder,

	// The position, in cells, of the cursor relative to the top of the contents.
	cursor_position: (usize, usize),

	// The last time we blinked the cursor.
	last_toggle_time: Instant,

	// The start of an escape sequence that has just been pressed, if they have.
	partial_escape: Option<Vec<u8>>,

	// The contents of the terminal display, as a Vec of rows of cells.
	contents: Vec<Vec<Cell>>,

	// The row of `contents` where the shell's screen starts. The cursor, and all writes,
	// are relative to this. It only moves when output scrolls off the bottom.
	screen_top: usize,

	// The row of `contents` shown at the top of the display. Normally the same as
	// `screen_top`, but the scrollbar can move it up into the history.
	view_top: usize,

	// The dimensions of the terminal screen, in cells.
	dimensions: (usize, usize),
	current_fg_color: Color,
	current_bg_color: Color,
	cursor_visible: bool,
	cursor_flash_on: bool,
	needs_render: bool,
}

impl TerminalState {
	pub fn new(cols: usize, rows: usize) -> Self {
		Self {
			decoder: UTF8Decoder::new(),
			cursor_position: (0, 0),
			partial_escape: None,
			contents: vec![vec![Cell::blank(); cols]; rows],
			screen_top: 0,
			view_top: 0,
			dimensions: (cols, rows),
			current_fg_color: Color::WHITE,
			current_bg_color: Color::BLACK,
			cursor_visible: true,
			needs_render: false,
			cursor_flash_on: true,
			last_toggle_time: Instant::now(),
		}
	}

	fn on_change_chars(&mut self) {
		self.needs_render = true;
		self.cursor_flash_on = true;
		self.last_toggle_time = Instant::now();
		self.view_top = self.screen_top;
	}

	pub fn handle_input(&mut self, input: &[u8]) {
		self.decoder.push_bytes(input);
		while let Some(byte) = self.decoder.peek_next_byte() {
			if let Some(escape) = self.partial_escape.as_mut() {
				self.decoder.next_byte();
				escape.push(byte);
				match ANSIEscapeSequence::read(&mut Cursor::new(escape)) {
					Ok(seq) => {
						self.handle_escape(seq);
						self.partial_escape = None;
						self.on_change_chars();
					}
					Err(AnsiParserError::IO(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
						// Wait for more bytes to complete the escape sequence
						continue;
					}
					Err(_) => {
						// Invalid escape sequence, discard it
						self.partial_escape = None;
					}
				}
				// Handle partial escape sequence
			} else if byte == b'\x1b' {
				self.decoder.next_byte(); // Consume the escape character
				self.partial_escape = Some(vec![]);
				self.on_change_chars();
			} else if byte == b'\n' {
				self.decoder.next_byte(); // Consume the newline
				self.cursor_position.0 = 0;
				self.move_cursor_y(self.cursor_position.1 + 1);
				self.on_change_chars();
			} else if byte == b'\r' {
				self.decoder.next_byte(); // Consume the carriage return
				self.cursor_position.0 = 0;
				self.on_change_chars();
			} else if let Some(ch) = self.decoder.next_char() {
				self.push_char(ch);
				self.on_change_chars();
			} else {
				break; // Wait for more bytes to form a complete character
			}
		}
	}

	fn move_cursor_y(&mut self, y: usize) {
		if y < self.dimensions.1 {
			self.cursor_position.1 = y;
		} else {
			let overflow = y - self.dimensions.1 + 1;
			self.cursor_position.1 = self.dimensions.1 - 1;
			// We hit the bottom of the terminal, so scroll up. If the view was following the
			// screen, keep it following; if it's been scrolled back into the history, leave it there.
			let view_following = self.view_top == self.screen_top;
			self.screen_top += overflow;
			if view_following {
				self.view_top = self.screen_top;
			}
			if self.contents.len() < (self.screen_top + self.dimensions.1) {
				// Add new blank lines if we haven't already scrolled past the end of the buffer
				self.contents
					.extend(vec![vec![Cell::blank(); self.dimensions.0]; overflow]);
			}
		}
	}

	fn handle_escape(&mut self, escape: ANSIEscapeSequence) {
		match escape {
			ANSIEscapeSequence::CursorPosition(c) => {
				self.cursor_position.0 = (c.0 as usize).saturating_sub(1).min(self.dimensions.0 - 1);
				self.move_cursor_y((c.1 as usize).saturating_sub(1));
			}
			ANSIEscapeSequence::CursorUp(n) => {
				self.cursor_position.1 = self.cursor_position.1.saturating_sub(n.0 as usize);
			}
			ANSIEscapeSequence::CursorDown(n) => {
				self.move_cursor_y(self.cursor_position.1 + n.0 as usize);
			}
			ANSIEscapeSequence::CursorForward(n) => {
				self.cursor_position.0 = (self.cursor_position.0 + n.0 as usize).min(self.dimensions.0 - 1);
			}
			ANSIEscapeSequence::CursorBack(n) => {
				self.cursor_position.0 = self.cursor_position.0.saturating_sub(n.0 as usize);
			}
			ANSIEscapeSequence::Color(c) => match c.0 {
				0 => {
					self.current_fg_color = Color::WHITE;
					self.current_bg_color = Color::BLACK;
				}
				30..=37 => {
					self.current_fg_color = color_code_to_color(c.0 - 30);
				}
				40..=47 => {
					self.current_bg_color = color_code_to_color(c.0 - 40);
				}
				90..=97 => {
					self.current_fg_color = color_code_to_color(c.0 - 90 + 8);
				}
				100..=107 => {
					self.current_bg_color = color_code_to_color(c.0 - 100 + 8);
				}
				_ => {}
			},
			ANSIEscapeSequence::CursorHide(_) => {
				self.cursor_visible = false;
			}
			ANSIEscapeSequence::CursorShow(_) => {
				self.cursor_visible = true;
			}
			ANSIEscapeSequence::EraseInLine(mode) => {
				let row = self.cursor_row();
				match mode.0 {
					0 => {
						for x in self.cursor_position.0..self.dimensions.0 {
							self.contents[row][x] = Cell::blank();
						}
					}
					1 => {
						for x in 0..=self.cursor_position.0 {
							self.contents[row][x] = Cell::blank();
						}
					}
					2 => {
						for x in 0..self.dimensions.0 {
							self.contents[row][x] = Cell::blank();
						}
					}
					_ => {}
				}
			}
			_ => {}
		}
	}

	// The row in `contents` that the cursor is on. `cursor_position` is relative to the
	// top of the screen, which is `screen_top` rows into `contents`.
	fn cursor_row(&self) -> usize {
		self.cursor_position.1 + self.screen_top
	}

	fn push_char(&mut self, ch: char) {
		let row = self.cursor_row();
		self.contents[row][self.cursor_position.0] = Cell {
			ch,
			fg_color: self.current_fg_color,
			bg_color: self.current_bg_color,
		};
		self.cursor_position.0 += 1;
		if self.cursor_position.0 >= self.dimensions.0 {
			self.cursor_position.0 = 0;
			self.move_cursor_y(self.cursor_position.1 + 1);
		}
	}
}

// Maps an ANSI colour index (0-15) to an opaque colour.
fn color_code_to_color(code: u8) -> Color {
	const COL_BLACK: Color = Color::rgb(0x00, 0x00, 0x00);
	const COL_RED: Color = Color::rgb(0x80, 0x00, 0x00);
	const COL_GREEN: Color = Color::rgb(0x00, 0x80, 0x00);
	const COL_YELLOW: Color = Color::rgb(0x80, 0x80, 0x00);
	const COL_BLUE: Color = Color::rgb(0x00, 0x00, 0x80);
	const COL_MAGENTA: Color = Color::rgb(0x80, 0x00, 0x80);
	const COL_CYAN: Color = Color::rgb(0x00, 0x80, 0x80);
	const COL_WHITE: Color = Color::rgb(0xC0, 0xC0, 0xC0);
	match code {
		0 => COL_BLACK,   // Black
		1 => COL_RED,     // Red
		2 => COL_GREEN,   // Green
		3 => COL_YELLOW,  // Yellow
		4 => COL_BLUE,    // Blue
		5 => COL_MAGENTA, // Magenta
		6 => COL_CYAN,    // Cyan
		7 => COL_WHITE,   // White
		// Bright variants, as greys getting lighter. Saturate so 12-15 stop at white.
		8..=15 => {
			let v = 0x80u8.saturating_add((code - 8).saturating_mul(0x20));
			Color::rgb(v, v, v)
		}
		_ => COL_BLACK,
	}
}

pub struct Terminal {
	font: BdfFont,
	state: Arc<Mutex<TerminalState>>,
}

impl ScrollTarget for Terminal {
	fn total_size(&self) -> (i32, i32) {
		let state = self.state.lock().unwrap();
		let glyph_size = self.font.glyph_size('a');
		(
			glyph_size.0 * state.contents[0].len() as i32,
			glyph_size.1 * state.contents.len() as i32,
		)
	}

	fn handle_scroll(&mut self, scroll_position: f32) {
		let mut state = self.state.lock().unwrap();
		// Choose the row from 0 to `screen_top` (the bottom of the history) to display at the top.
		// This only moves the view; the shell keeps writing at `screen_top`.
		let end = state.screen_top;
		state.view_top = ((end as f32 * scroll_position).round() as usize).min(end);
		state.needs_render = true;
	}

	fn scroll_position(&self) -> f32 {
		let state = self.state.lock().unwrap();
		if state.screen_top == 0 {
			return 0.;
		}

		state.view_top as f32 / state.screen_top as f32
	}
}

impl Terminal {
	pub fn new(state: Arc<Mutex<TerminalState>>) -> Self {
		Self {
			font: BdfFont::from_bdf_data(include_bytes!("../assets/ter-u16n.bdf") as &[u8]).unwrap(),
			state,
		}
	}
}

impl Widget for Terminal {
	type Event = ();

	fn handle_event(&mut self, _event: &qui::AppEvent) -> Vec<Self::Event> {
		Vec::new()
	}

	fn next_wakeup(&self) -> Option<std::time::Duration> {
		let state = self.state.lock().unwrap();
		if !state.cursor_visible {
			return None;
		}

		let time_since_last_blink = (Instant::now() - state.last_toggle_time).as_millis();
		if time_since_last_blink >= CURSOR_BLINK_MILLIS {
			return Some(Duration::ZERO);
		}

		Some(Duration::from_millis(
			(CURSOR_BLINK_MILLIS - time_since_last_blink) as u64,
		))
	}

	fn needs_render(&self) -> bool {
		let state = self.state.lock().unwrap();
		state.needs_render || (Instant::now() - state.last_toggle_time).as_millis() >= CURSOR_BLINK_MILLIS
	}

	fn render(&mut self, canvas: &mut qui::Canvas) {
		let mut state = self.state.lock().unwrap();
		let (char_width, char_height) = self.font.measure_text("a");
		let font_descent = self.font.font_descent.unwrap_or(0);
		canvas.fill_rect(Rect::new(0, 0, canvas.width, canvas.height), Color::BLACK);
		let cursor_flash_changed = (Instant::now() - state.last_toggle_time).as_millis() >= CURSOR_BLINK_MILLIS;

		if cursor_flash_changed {
			state.cursor_flash_on = !state.cursor_flash_on;
			state.last_toggle_time = Instant::now();
		}

		for (y, row) in state
			.contents
			.iter()
			.skip(state.view_top)
			.take(state.dimensions.1)
			.enumerate()
		{
			for (x, ch) in row.iter().enumerate() {
				// The background fills the whole cell. draw_text offsets its y by the glyph's box, so it
				// needs the descent taken off to land in the same cell.
				let row_top = y as i32 * char_height;
				let row_origin_y = row_top - font_descent;
				canvas.fill_rect(
					Rect::new((x * char_width as usize) as i32, row_top, char_width, char_height),
					ch.bg_color,
				);
				canvas.draw_text(
					&self.font,
					(x * char_width as usize) as i32,
					row_origin_y,
					&ch.ch.to_string(),
					ch.fg_color,
				);
			}
		}

		// The cursor lives on the screen, so only draw it if that part of the screen is in view.
		let cursor_row = state.cursor_row();
		let cursor_in_view = cursor_row >= state.view_top && cursor_row < state.view_top + state.dimensions.1;
		if state.cursor_visible && cursor_in_view {
			let cursor_flash_color = if state.cursor_flash_on {
				Color::WHITE
			} else {
				Color::BLACK
			};
			canvas.fill_rect(
				Rect::new(
					state.cursor_position.0 as i32 * char_width,
					(cursor_row - state.view_top) as i32 * char_height,
					char_width,
					char_height,
				),
				cursor_flash_color,
			);
		}

		state.needs_render = false;
	}

	fn size_hint(&self) -> (i32, i32) {
		let (char_width, char_height) = self.font.measure_text("a");
		let state = self.state.lock().unwrap();
		(
			state.dimensions.0 as i32 * char_width,
			state.dimensions.1 as i32 * char_height,
		)
	}
}
