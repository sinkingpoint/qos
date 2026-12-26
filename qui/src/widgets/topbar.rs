use crate::{Widget, canvas::Color, geometry::Rect};

const TOP_BAR_COLOR: Color = Color::from_raw(0xFF202020);

#[derive(Debug)]
pub enum TopBarEvent {
	DragStarted(u32),
}

pub struct TopBar {
	pub label: String,
	pub width: i32,
}

impl TopBar {
	pub const HEIGHT: i32 = 30;
	pub fn new(label: String) -> Self {
		Self { label, width: 100 }
	}
}

impl Widget for TopBar {
	type Event = TopBarEvent;

	fn handle_event(&mut self, event: &crate::AppEvent) -> Vec<Self::Event> {
		if let crate::AppEvent::PointerButton {
			button,
			pressed,
			serial,
			..
		} = event && *button == 0x110
			&& *pressed
		{
			return vec![TopBarEvent::DragStarted(*serial)];
		}

		if let crate::AppEvent::Resize { width, .. } = event {
			self.width = *width;
		}

		Vec::new()
	}

	fn render(&mut self, canvas: &mut crate::Canvas) {
		canvas.fill_rect(Rect::new(0, 0, self.width, Self::HEIGHT), TOP_BAR_COLOR);
	}

	fn size_hint(&self) -> (i32, i32) {
		(self.width, Self::HEIGHT)
	}

	fn needs_render(&self) -> bool {
		false
	}
}
