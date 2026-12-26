use std::cmp;

use crate::{
	AppEvent, Widget,
	canvas::Color,
	geometry::{Rect, translate_event},
};

const SCROLLBAR_WIDTH: i32 = 10;
// Muted greys: the track sits just above a black background, the thumb stands out without shouting.
const SCROLLBAR_TRACK_COLOR: Color = Color::from_raw(0xFF1C1C1C);
const SCROLLBAR_THUMB_COLOR: Color = Color::from_raw(0xFF555555);

pub enum ScrollBarEvent {
	ScrolledTo(f32), // Scroll position as a fraction between 0.0 and 1.0
}

pub struct Scrollbar {
	pub thumb_height: i32,
	pub height: i32,
	pub scroll_position: f32, // Fraction between 0.0 and 1.
	pub start_drag_y: Option<i32>,
	pub needs_rerender: bool,
}

impl Default for Scrollbar {
	fn default() -> Self {
		Self {
			thumb_height: 0,
			height: 0,
			scroll_position: 0.,
			start_drag_y: None,
			needs_rerender: false,
		}
	}
}

impl Scrollbar {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn recalculate_thumb_size(&mut self, container_height: u32) {
		// container_height is the large one, self.height is the visible height
		// visible_height_to_total_height_ratio calculates how big the total size is relative to the visible size
		// e.g. if the total display is 300px, but we can only display 100px, this is 0.333...
		let visible_height_to_total_height_ratio = self.height as f64 / container_height as f64;

		// normalised_height then becomes how big the thumb is relative to the visible size, e.g. it's
		// 33% of the visible size when the total size to be displayed is 3x as big as what can be.
		let normalised_height = visible_height_to_total_height_ratio * self.height as f64;

		// And then clamp it to the total size of the visible container, so we don't get into weird situations
		// when there is nothing to scroll.
		self.thumb_height = (normalised_height as i32).clamp(0, self.height);
	}
}

impl Widget for Scrollbar {
	type Event = ScrollBarEvent;

	fn handle_event(&mut self, event: &crate::AppEvent) -> Vec<Self::Event> {
		let target_bounds = Rect::new(
			0,
			((self.height - self.thumb_height) as f32 * self.scroll_position) as i32,
			SCROLLBAR_WIDTH,
			self.thumb_height,
		);

		match event {
			AppEvent::Resize { height, .. } => {
				self.height = *height;
			}
			AppEvent::PointerButton {
				x, y, button, pressed, ..
			} if *button == 0x110 && *pressed && target_bounds.contains(*x, *y) => {
				self.start_drag_y = Some(*y);
				return vec![ScrollBarEvent::ScrolledTo(self.scroll_position)];
			}
			AppEvent::PointerButton { button, pressed, .. } if *button == 0x110 && !*pressed => {
				self.start_drag_y = None;
			}
			AppEvent::PointerMotion { x, y } if let Some(start_y) = self.start_drag_y => {
				if self.height <= self.thumb_height {
					// There's nothing to scroll.
					return vec![];
				}

				let delta_y = *y - start_y;
				self.start_drag_y = Some(*y);
				let normalized_delta_y = delta_y as f32 / (self.height - self.thumb_height) as f32;
				let new_scroll_position = (self.scroll_position + normalized_delta_y).clamp(0.0, 1.0);

				// If we actually moved, then emit an event.
				if (new_scroll_position - self.scroll_position).abs() > f32::EPSILON {
					self.scroll_position = new_scroll_position;
					self.needs_rerender = true;
					return vec![ScrollBarEvent::ScrolledTo(self.scroll_position)];
				}
			}
			_ => {}
		}
		Vec::new()
	}

	fn render(&mut self, canvas: &mut crate::canvas::Canvas) {
		// Render the scrollbar background
		canvas.fill_rect(Rect::new(0, 0, SCROLLBAR_WIDTH, self.height), SCROLLBAR_TRACK_COLOR);
		let thumb_y = ((self.height - self.thumb_height) as f32 * self.scroll_position) as i32;
		if self.thumb_height > 0 && self.thumb_height <= self.height {
			canvas.fill_rounded_rectangle(
				Rect::new(0, thumb_y, SCROLLBAR_WIDTH, self.thumb_height),
				(SCROLLBAR_WIDTH / 3) as u32,
				SCROLLBAR_THUMB_COLOR,
			);
		}

		self.needs_rerender = false;
	}

	fn size_hint(&self) -> (i32, i32) {
		(SCROLLBAR_WIDTH, self.height)
	}

	fn needs_render(&self) -> bool {
		self.needs_rerender
	}
}

pub trait ScrollTarget {
	// Returns the total size, in pixels, of the underlying target.
	fn total_size(&self) -> (i32, i32);

	// Handles a scroll event, where scroll_position is 0 -> 1.
	fn handle_scroll(&mut self, scroll_position: f32);

	// Returns the current scroll position, used for moving the scrollbar from the target.
	fn scroll_position(&self) -> f32;
}

pub struct ScrollView<W: Widget + ScrollTarget + 'static> {
	widget: Box<W>,
	scrollbar: Scrollbar,
	width: i32,
	height: i32,
}

impl<W: Widget + ScrollTarget + 'static> ScrollView<W> {
	pub fn new(w: W) -> Self {
		Self {
			widget: Box::new(w),
			scrollbar: Scrollbar::new(),
			width: 0,
			height: 0,
		}
	}
}

impl<W: Widget + ScrollTarget + 'static> Widget for ScrollView<W> {
	type Event = W::Event;
	fn handle_event(&mut self, event: &AppEvent) -> Vec<Self::Event> {
		if let AppEvent::Resize { width, height } = event {
			self.width = *width;
			self.height = *height;
		}

		let events = self
			.scrollbar
			.handle_event(&translate_event(event, self.width - SCROLLBAR_WIDTH, 0));
		for event in events {
			let ScrollBarEvent::ScrolledTo(scroll_position) = event;
			self.widget.handle_scroll(scroll_position);
		}

		self.widget.handle_event(event)
	}

	fn next_wakeup(&self) -> Option<std::time::Duration> {
		self.widget.next_wakeup()
	}

	fn needs_render(&self) -> bool {
		self.scrollbar.needs_render() || self.widget.needs_render()
	}

	fn render(&mut self, canvas: &mut crate::Canvas) {
		let (_, total_height) = self.widget.total_size();
		self.scrollbar.recalculate_thumb_size(total_height as u32);
		if self.scrollbar.start_drag_y.is_none() {
			self.scrollbar.scroll_position = self.widget.scroll_position();
		}
		self.widget
			.render(&mut canvas.sub(Rect::new(0, 0, self.width - SCROLLBAR_WIDTH, self.height)));

		self.scrollbar.render(&mut canvas.sub(Rect::new(
			self.width - SCROLLBAR_WIDTH,
			0,
			SCROLLBAR_WIDTH,
			self.height,
		)));
	}

	fn size_hint(&self) -> (i32, i32) {
		let container_size = self.widget.size_hint();
		let scroll_bar_size = self.scrollbar.size_hint();

		(
			container_size.0 + scroll_bar_size.0,
			cmp::max(container_size.1, scroll_bar_size.1),
		)
	}
}
