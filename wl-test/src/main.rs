use qui::{font::{BdfFont, Font}, Anchor, AppEvent, Color, Layer, LayerSurface, Rect, Scene, Widget, Window};

const SPLEEN_BDF: &[u8] = include_bytes!("../assets/ter-u16n.bdf");

fn main() -> std::io::Result<()> {
	let font = BdfFont::from_bdf_data(SPLEEN_BDF).unwrap();
	let mut app = Window::new(400, 300)?;
	let mut bar = LayerSurface::new(0, 30, Layer::Top, Anchor::Left | Anchor::Right | Anchor::Top)?;
	let mut cursor: Option<(i32, i32)> = None;
	let mut button_pressed = false;
	let mut last_key: u32 = 0;

	let mut scene = Scene::new(400, 300);
	let _button_handle = scene.add_widget(qui::Button::new("Click me".to_string()), 150, 100);

	draw_frame(&mut app, cursor, button_pressed, last_key);
	scene.render(&mut app.canvas().expect("no canvas ready"));
	app.commit_frame()?;

	draw_bar(&mut bar, &font);
	bar.commit_frame()?;

	loop {
		let Some((object_id, ctx_event)) = app.poll(None)? else {
			continue;
		};

		let Some(event) = app.handle_event(object_id, &ctx_event)? else {
			continue;
		};

		scene.handle_event(&event);
		match event {
			AppEvent::RenderReady => {
				draw_frame(&mut app, cursor, button_pressed, last_key);
				scene.render(&mut app.canvas().expect("no canvas ready"));
				app.commit_frame()?;
			}
			AppEvent::PointerMotion { x, y } => cursor = Some((x, y)),
			AppEvent::PointerButton { button, pressed, .. } => {
				if button == 0x110 {
					button_pressed = pressed;
				}
			}
			AppEvent::Keyboard { keycode, pressed, .. } => {
				if pressed {
					last_key = keycode;
				}
			}
			AppEvent::Close => break,
			AppEvent::Resize { .. } | AppEvent::Focus | AppEvent::Unfocus => {}
		}

		// Drain bar events non-blocking so its socket doesn't fill up.
		if bar.is_event_for(object_id) {
			let bar_event = bar.handle_event(object_id, ctx_event)?;
			if matches!(bar_event, Some(AppEvent::RenderReady)) {
				draw_bar(&mut bar, &font);
				bar.commit_frame()?;
			}
		}

		while let Some(scene_event) = scene.poll() {
			if let Some(button_event) = _button_handle.extract(&scene_event) {
				match button_event {
					qui::ButtonEvent::Clicked => println!("Button clicked!"),
				}
			}
		}
	}

	Ok(())
}

fn draw_bar(bar: &mut LayerSurface, font: &BdfFont) {
	let mut canvas = bar.canvas().expect("no canvas ready");
	canvas.fill(Color::from_raw(0xFF1A1A2E));
	canvas.draw_text(font, 10, 8 + font.ascent(), "wl-test", Color::WHITE);
}

fn draw_frame(app: &mut Window, cursor: Option<(i32, i32)>, button_pressed: bool, last_key: u32) {
	let mut canvas = app.canvas().expect("no canvas ready");

	canvas.fill(Color::from_raw(0xFF222244));

	let bar_colour = if last_key > 0 {
		let palette = [
			0xFFFF4444, 0xFF44FF44, 0xFF4444FF, 0xFF44FFFF, 0xFFFF44FF, 0xFFFFFF44, 0xFFFF8800, 0xFF00FF88,
		];
		Color::from_raw(palette[(last_key as usize) % palette.len()])
	} else {
		Color::from_raw(0xFF333333)
	};
	let w = canvas.width;
	canvas.fill_rect(Rect::new(0, 0, w, 30), bar_colour);

	if let Some((cx, cy)) = cursor {
		let colour = if button_pressed {
			Color::from_raw(0xFFFF4444)
		} else {
			Color::from_raw(0xFFFFFF00)
		};
		canvas.fill_rect(Rect::new(cx - 15, cy - 15, 30, 30), colour);
	}
}
