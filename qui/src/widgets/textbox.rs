use std::time::{Duration, Instant};

use crate::{
	AppEvent, Canvas, Color,
	KeySym::{KBackSpace, KLeft, KRight},
	Rect, Widget,
	font::{Font, SizedOpenTypeFont},
};
pub enum TextBoxEvent {}

const CURSOR_BLINK_MILLIS: u128 = 500;

pub struct TextBox {
	pub width: i32,
	pub height: i32,
	pub placeholder: Option<String>,
	pub contents: String,
	pub color: Color,
	pub background_color: Color,
	font: SizedOpenTypeFont,
	needs_render: bool,
	last_caret_flip: Instant,
	caret_on: bool,
	caret_position: usize,
	focused: bool,
}

impl TextBox {
	pub fn new(font: SizedOpenTypeFont, width: i32, height: i32) -> Self {
		Self {
			width,
			height,
			placeholder: None,
			contents: String::new(),
			color: Color::WHITE,
			background_color: Color::BLACK,
			font,
			needs_render: true,
			last_caret_flip: Instant::now(),
			caret_on: true,
			caret_position: 0,
			focused: false,
		}
	}
}

impl Widget for TextBox {
	type Event = TextBoxEvent;

	fn handle_event(&mut self, event: &AppEvent) -> Vec<Self::Event> {
		if let AppEvent::Keyboard { pressed, keysym, .. } = event
			&& *pressed
			&& let Some(keysym) = keysym
		{
			if matches!(keysym, KBackSpace)
				&& self.caret_position != 0
				&& let Some((previous_point, _)) = self.contents[..self.caret_position].char_indices().next_back()
			{
				self.contents.drain(previous_point..self.caret_position);
				self.caret_position = previous_point;
			} else if matches!(keysym, KLeft)
				&& self.caret_position != 0
				&& let Some((previous_point, _)) = self.contents[..self.caret_position].char_indices().next_back()
			{
				self.caret_position = previous_point;
			} else if matches!(keysym, KRight)
				&& self.caret_position != self.contents.len()
				&& let Some((_, c)) = self.contents[self.caret_position..].char_indices().next()
			{
				self.caret_position += c.len_utf8();
			}
			self.last_caret_flip = Instant::now();
			self.caret_on = true;
			self.needs_render = true;

			let Some(keycode) = keysym.to_utf32() else {
				return Vec::new();
			};

			let c = char::from_u32(keycode).unwrap_or('\0');
			if !c.is_control() {
				self.contents.insert(self.caret_position, c);
				self.caret_position += c.len_utf8();
			}
		} else if let AppEvent::Focus = event {
			self.focused = true;
			self.needs_render = true;
		} else if let AppEvent::Unfocus = event {
			self.focused = false;
			self.needs_render = true;
		}
		Vec::new()
	}

	fn render(&mut self, canvas: &mut Canvas) {
		let to_draw = if self.contents.is_empty() {
			self.placeholder.as_deref().unwrap_or("")
		} else {
			&self.contents
		};

		canvas.fill_rect(Rect::new(0, 0, self.width, self.height), self.background_color);

		// The line of text is centred in the box, and the caret runs from the top of that line to the bottom.
		let line_top = (self.height - self.font.line_height()) / 2;
		canvas.draw_text(&self.font, 0, line_top + self.font.ascent(), to_draw, self.color);

		if self.focused {
			let cursor_flash_changed = (Instant::now() - self.last_caret_flip).as_millis() >= CURSOR_BLINK_MILLIS;

			if cursor_flash_changed {
				self.caret_on = !self.caret_on;
				self.last_caret_flip = Instant::now();
			}

			let (text_width, line_height) = self.font.measure_text(&self.contents[..self.caret_position]);
			if self.caret_on {
				canvas.fill_rect(Rect::new(text_width, line_top, 3, line_height), self.color);
			}
		}

		self.needs_render = false;
	}

	fn size_hint(&self) -> (i32, i32) {
		(self.width, self.height)
	}

	fn needs_render(&self) -> bool {
		self.needs_render || (Instant::now() - self.last_caret_flip).as_millis() >= CURSOR_BLINK_MILLIS
	}

	fn can_take_focus(&self) -> bool {
		true
	}

	fn next_wakeup(&self) -> Option<Duration> {
		if !self.focused {
			// No cursor blink if we're not focused.
			return None;
		}

		let time_since_last_blink = (Instant::now() - self.last_caret_flip).as_millis();
		if time_since_last_blink >= CURSOR_BLINK_MILLIS {
			return Some(Duration::ZERO);
		}

		Some(Duration::from_millis(
			(CURSOR_BLINK_MILLIS - time_since_last_blink) as u64,
		))
	}
}
