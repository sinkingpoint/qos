use crate::{
	AppEvent,
	canvas::{Canvas, Color},
	geometry::Rect,
	widgets::Widget,
};

pub enum ButtonEvent {
	Clicked,
}

pub struct Button {
	pub width: i32,
	pub height: i32,
	pub label: String,
	hovered: bool,
	pressed: bool,
	needs_render: bool,
}

impl Button {
	pub fn new(label: String) -> Self {
		Self {
			width: 100,
			height: 30,
			label,
			hovered: false,
			pressed: false,
			needs_render: false,
		}
	}
}

impl Widget for Button {
	type Event = ButtonEvent;

	fn handle_event(&mut self, event: &AppEvent) -> Vec<ButtonEvent> {
		if let AppEvent::PointerMotion { x, y } = event {
			let old_hovered = self.hovered;
			self.hovered = *x >= 0 && *x < self.width && *y >= 0 && *y < self.height;
			self.needs_render |= self.hovered != old_hovered;
		}
		if let AppEvent::PointerButton {
			button, pressed, x, y, ..
		} = event && *button == 0x110
		{
			let old_pressed = self.pressed;
			self.pressed = *pressed && *x >= 0 && *x < self.width && *y >= 0 && *y < self.height;
			self.needs_render |= self.pressed != old_pressed;
			if self.pressed {
				return vec![ButtonEvent::Clicked];
			}
		}
		Vec::new()
	}

	fn render(&mut self, canvas: &mut Canvas) {
		let color = if self.pressed {
			Color::from_raw(0xFF5555AA)
		} else if self.hovered {
			Color::from_raw(0xFF5555FF)
		} else {
			Color::from_raw(0xFF3333AA)
		};
		canvas.fill_rect(Rect::new(0, 0, self.width, self.height), color);
		self.needs_render = false;
	}

	fn size_hint(&self) -> (i32, i32) {
		(self.width, self.height)
	}

	fn needs_render(&self) -> bool {
		self.needs_render
	}
}
