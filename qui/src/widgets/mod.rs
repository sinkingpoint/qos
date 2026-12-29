use std::{any::Any, time::Duration};

use crate::{AppEvent, canvas::Canvas};

mod button;
mod scrollview;
mod textbox;
mod topbar;
pub use button::{Button, ButtonEvent};
pub use scrollview::{ScrollBarEvent, ScrollTarget, ScrollView, Scrollbar};
pub use textbox::{TextBox, TextBoxEvent};
pub use topbar::{TopBar, TopBarEvent};

pub trait Widget {
	type Event: 'static;
	fn handle_event(&mut self, event: &AppEvent) -> Vec<Self::Event>;
	fn render(&mut self, canvas: &mut Canvas);
	fn size_hint(&self) -> (i32, i32);
	fn needs_render(&self) -> bool;

	// Returns how long until the next main loop should wake up to handle
	// this component.
	fn next_wakeup(&self) -> Option<Duration> {
		None
	}

	// Returns true if this widget can take focus.
	fn can_take_focus(&self) -> bool {
		false
	}
}

/// Type-erased wrapper so Scene can hold heterogeneous widgets in a Vec.
pub(crate) trait AnyWidget {
	fn handle_event_any(&mut self, event: &AppEvent) -> Vec<Box<dyn Any>>;
	fn render(&mut self, canvas: &mut Canvas);
	fn size_hint(&self) -> (i32, i32);
	fn next_wakeup(&self) -> Option<Duration>;
	fn needs_render(&self) -> bool;
	fn can_take_focus(&self) -> bool;
}

impl<W: Widget> AnyWidget for W {
	fn handle_event_any(&mut self, event: &AppEvent) -> Vec<Box<dyn Any>> {
		self.handle_event(event)
			.into_iter()
			.map(|e| Box::new(e) as Box<dyn Any>)
			.collect()
	}
	fn render(&mut self, canvas: &mut Canvas) {
		<Self as Widget>::render(self, canvas);
	}

	fn size_hint(&self) -> (i32, i32) {
		<Self as Widget>::size_hint(self)
	}

	fn next_wakeup(&self) -> Option<Duration> {
		<Self as Widget>::next_wakeup(self)
	}

	fn needs_render(&self) -> bool {
		<Self as Widget>::needs_render(self)
	}

	fn can_take_focus(&self) -> bool {
		<Self as Widget>::can_take_focus(self)
	}
}
