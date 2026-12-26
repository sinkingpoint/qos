use std::{any::Any, marker::PhantomData};

use crate::{
	AppEvent,
	canvas::Canvas,
	geometry::{Rect, translate_event},
	widgets::{AnyWidget, Widget},
};

/// Opaque fired event from the scene. Use `WidgetHandle::extract` to get a typed value.
pub struct SceneEvent(usize, Box<dyn Any>);

pub struct WidgetHandle<E: 'static> {
	index: usize,
	_phantom: PhantomData<E>,
}

impl<E: 'static> WidgetHandle<E> {
	pub fn extract<'a>(&self, event: &'a SceneEvent) -> Option<&'a E> {
		if event.0 == self.index {
			event.1.downcast_ref::<E>()
		} else {
			None
		}
	}
}

struct WidgetContainer {
	widget: Box<dyn AnyWidget>,
	boundary: Rect,
}

pub struct Scene {
	widgets: Vec<WidgetContainer>,
	pending: Vec<SceneEvent>,
	width: i32,
	height: i32,
}

impl Scene {
	pub fn new(width: i32, height: i32) -> Self {
		Self {
			widgets: Vec::new(),
			pending: Vec::new(),
			width,
			height,
		}
	}

	pub fn add_widget<W: Widget + 'static>(&mut self, mut widget: W, x: i32, y: i32) -> WidgetHandle<W::Event> {
		// First, send a resize event so the widget can set its initial size hint.
		// The widget only gets the space from its position to the edge of the scene.
		widget.handle_event(&AppEvent::Resize {
			width: (self.width - x).max(0),
			height: (self.height - y).max(0),
		});
		let index = self.widgets.len();
		let (width, height) = widget.size_hint();
		self.widgets.push(WidgetContainer {
			widget: Box::new(widget),
			boundary: Rect { x, y, width, height },
		});
		WidgetHandle {
			index,
			_phantom: PhantomData,
		}
	}

	pub fn handle_event(&mut self, event: &AppEvent) {
		for (i, container) in self.widgets.iter_mut().enumerate() {
			let translated = translate_event(event, container.boundary.x, container.boundary.y);
			match &translated {
				AppEvent::PointerMotion { x, y } | AppEvent::PointerButton { x, y, .. }
					if (*x < 0 || *x >= container.boundary.width || *y < 0 || *y >= container.boundary.height) =>
				{
					continue;
				}
				_ => {}
			}

			self.pending.extend(
				container
					.widget
					.handle_event_any(&translated)
					.into_iter()
					.map(|e| SceneEvent(i, e)),
			);
		}
	}

	pub fn poll(&mut self) -> Option<SceneEvent> {
		self.pending.pop()
	}
}

impl Widget for Scene {
	type Event = SceneEvent;

	fn handle_event(&mut self, event: &AppEvent) -> Vec<Self::Event> {
		self.handle_event(event);
		std::mem::take(&mut self.pending)
	}

	fn next_wakeup(&self) -> Option<std::time::Duration> {
		self.widgets.iter().filter_map(|w| w.widget.next_wakeup()).min()
	}

	fn needs_render(&self) -> bool {
		self.widgets.iter().any(|w| w.widget.needs_render())
	}

	fn render(&mut self, canvas: &mut Canvas) {
		let mut canvas = canvas.sub(0, 0, self.width, self.height);
		for container in &mut self.widgets {
			let mut sub = canvas.sub(
				container.boundary.x,
				container.boundary.y,
				container.boundary.width,
				container.boundary.height,
			);
			container.widget.render(&mut sub);
		}
	}

	fn size_hint(&self) -> (i32, i32) {
		(self.width, self.height)
	}
}
