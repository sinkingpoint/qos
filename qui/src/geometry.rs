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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

	pub fn intersection(&self, r: &Rect) -> Option<Rect> {
		let x_min = self.x.max(r.x);
		let x_max = (self.x + self.width).min(r.x + r.width);

		let y_min = self.y.max(r.y);
		let y_max = (self.y + self.height).min(r.y + r.height);

		if (x_max <= x_min) || (y_max <= y_min) {
			return None;
		}

		Some(Rect::new(x_min, y_min, x_max - x_min, y_max - y_min))
	}

	// Returns the total area of the rectangle, w*h
	pub fn area(&self) -> i32 {
		self.width * self.height
	}

	// Returns the result of merging this rect with a new one, and a bool indicating
	// if if was a "clean" merge - there is no pixel in the resulting rect that isn't in the source two.
	pub fn union(&self, r: &Rect) -> (Rect, bool) {
		let left = r.x.min(self.x);
		let right = (r.x + r.width).max(self.x + self.width);
		let top = r.y.min(self.y);
		let bottom = (r.y + r.height).max(self.y + self.height);

		let new_rect = Rect::new(left, top, right - left, bottom - top);
		let intersection_size = self.intersection(r).map(|r| r.area()).unwrap_or(0);
		let is_clean = self.area() + r.area() - intersection_size >= new_rect.area();

		(new_rect, is_clean)
	}
}
