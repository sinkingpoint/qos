//! A window with a single text box in it, for trying out the text box by hand.
//!
//! Run it under any Wayland compositor, e.g. a nested weston:
//!
//!     weston &
//!     WAYLAND_DISPLAY=wayland-1 cargo run -p qui --example textbox
//!
//! It loads DejaVu Sans Mono from the repo by default. Pass a path to use another font, e.g. inside the qos
//! image: `textbox /usr/share/fonts/DejaVuSansMono.ttf`.

use qui::{
	App, AppEvent, Pollable, TextBox,
	font::{OpenTypeFont, SizedOpenTypeFont},
};

const WIDTH: i32 = 400;
const HEIGHT: i32 = 40;

fn main() {
	let font_path = std::env::args()
		.nth(1)
		.unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../configs/fonts/DejaVuSansMono.ttf").to_string());
	let font = OpenTypeFont::from_file(&font_path).unwrap_or_else(|e| panic!("failed to load {font_path}: {e}"));

	let mut textbox = TextBox::new(SizedOpenTypeFont::new(font, 16), WIDTH, HEIGHT);
	textbox.placeholder = Some("Type something...".to_string());

	let mut app = App::new("textbox", WIDTH, HEIGHT).expect("failed to create app");
	app.set_content(textbox);
	app.render().expect("failed to render app");

	// Only draw again once the compositor says the last frame is done.
	let mut render_ready = false;
	loop {
		match app
			.poll::<std::os::fd::BorrowedFd>(&[])
			.expect("failed to poll app events")
		{
			Pollable::WidgetEvent(object_id, event) => {
				if !app.is_event_for(object_id) {
					continue;
				}

				// The window and the scene, and so the text box, see the event first.
				match app.handle_event(object_id, &event).expect("failed to handle app event") {
					Some(AppEvent::RenderReady) => render_ready = true,
					Some(AppEvent::Close) => break,
					_ => {}
				}
			}
			Pollable::None | Pollable::UserFd(_) => {}
		}

		if app.needs_render() && render_ready {
			app.render().expect("failed to render app");
			render_ready = false;
		}
	}
}
