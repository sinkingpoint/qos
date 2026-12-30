use std::time::{Duration, Instant};

use qui::{
	Anchor, AppEvent, Color, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceOptions, WaylandContext,
	font::{Font, OpenTypeFont, SizedOpenTypeFont},
};

const SEARCH_BAR_WIDTH: i32 = 600;
const SEARCH_BAR_HEIGHT: i32 = 48;

fn main() -> std::io::Result<()> {
	let font = OpenTypeFont::from_file("/usr/share/fonts/DejaVuSansMono.ttf").unwrap();
	let font = SizedOpenTypeFont::new(font, 16);
	let context = WaylandContext::connect()?;
	let mut bar = LayerSurface::new_with_context(
		context.clone(),
		0,
		30,
		Layer::Top,
		Anchor::Left | Anchor::Right | Anchor::Top,
	)?;
	let mut background = LayerSurface::new_with_context(
		context.clone(),
		0,
		0,
		Layer::Bottom,
		Anchor::Left | Anchor::Right | Anchor::Top | Anchor::Bottom,
	)?;

	// The launcher sits centred in the top half of the screen. Layer shell can only place a surface against edges,
	// so anchor it to the top (which also centres it left to right) and push it down with a margin.
	let (_, output_height) = context
		.borrow()
		.output_size()
		.ok_or_else(|| std::io::Error::other("the compositor didn't say how big the output is"))?;
	let search_bar_top = ((output_height / 2 - SEARCH_BAR_HEIGHT) / 2).max(0);
	let search_bar = LayerSurface::new_with_options(
		context.clone(),
		SEARCH_BAR_WIDTH,
		SEARCH_BAR_HEIGHT,
		// Overlay, so it's above windows. Not Top: qui gives top layer surfaces an exclusive zone, for the bar.
		Layer::Overlay,
		Anchor::Top,
		LayerSurfaceOptions {
			margin: (search_bar_top, 0, 0, 0),
			// It's for typing into, so it takes the keyboard while it's up.
			keyboard_interactivity: KeyboardInteractivity::Full,
		},
	)?;

	draw_bar(&mut bar, &font);
	draw_background(&mut background);

	let mut last_bar_render = Instant::now();
	let mut bar_render_ready = false;

	loop {
		let current_time = Instant::now();
		let time_since_last_render = current_time.saturating_duration_since(last_bar_render);
		let time_till_next_render = if bar_render_ready {
			Some(Duration::from_secs(1).saturating_sub(time_since_last_render))
		} else {
			None
		};
		let next_event = context.borrow_mut().poll(time_till_next_render)?;
		if let Some((object_id, event)) = next_event {
			if bar.is_event_for(object_id) {
				let bar_event = bar.handle_event(object_id, event)?;
				if matches!(bar_event, Some(AppEvent::RenderReady)) {
					bar_render_ready = true;
				}
			} else if background.is_event_for(object_id) {
				background.handle_event(object_id, event)?;
			}
		}

		if bar_render_ready && last_bar_render.elapsed() >= std::time::Duration::from_secs(1) {
			draw_bar(&mut bar, &font);
			last_bar_render = std::time::Instant::now();
			bar_render_ready = false;
		}
	}
}

fn draw_bar(bar: &mut LayerSurface, font: &SizedOpenTypeFont) {
	let Some(mut canvas) = bar.canvas() else {
		return;
	};
	canvas.fill(Color::from_raw(0xFF1A1A2E));

	let current_time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
	let (tw, th) = font.measure_text(&current_time);
	canvas.draw_text(
		font,
		canvas.width - tw - 10,
		(30 - th) / 2 + font.ascent(),
		&current_time,
		Color::WHITE,
	);
	if let Err(e) = bar.commit_frame() {
		eprintln!("[desktop] draw bar commit error: {}", e);
	}
}

fn draw_background(background: &mut LayerSurface) {
	let Some(mut canvas) = background.canvas() else {
		return;
	};
	canvas.fill(Color::from_raw(0xFF16213E));
	if let Err(e) = background.commit_frame() {
		eprintln!("[desktop] draw background commit error: {}", e);
	}
}
