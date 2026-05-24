use crate::AppEvent;

pub fn translate_event(event: &AppEvent, dx: i32, dy: i32) -> AppEvent {
	match event {
		AppEvent::PointerMotion { x, y } => AppEvent::PointerMotion { x: x - dx, y: y - dy },
		AppEvent::PointerButton {
			x,
			y,
			button,
			pressed,
			serial,
		} => AppEvent::PointerButton {
			x: x - dx,
			y: y - dy,
			button: *button,
			pressed: *pressed,
			serial: *serial,
		},
		other => other.clone(),
	}
}

#[derive(Debug)]
pub struct Rect {
	pub x: i32,
	pub y: i32,
	pub width: i32,
	pub height: i32,
}

impl Rect {
	pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
		Self { x, y, width, height }
	}

	pub fn contains(&self, x: i32, y: i32) -> bool {
		x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
	}
}
