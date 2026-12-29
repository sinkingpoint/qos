use std::{io, os::fd::AsFd};

use nix::poll::{PollFd, PollFlags, poll};

use crate::{AppEvent, Scene, TopBar, TopBarEvent, Widget, WidgetHandle, Window, context::ContextEvent};

pub struct App {
	window: Window,
	scene: Scene,
	top_bar: WidgetHandle<TopBarEvent>,
}

impl App {
	pub fn new(title: impl Into<String>, width: i32, height: i32) -> io::Result<Self> {
		let window = Window::new(width, height + TopBar::HEIGHT)?;
		let mut scene = Scene::new(width, height + TopBar::HEIGHT);
		let top_bar = scene.add_widget(TopBar::new(title.into()), 0, 0);
		Ok(Self { window, scene, top_bar })
	}

	pub fn set_content<W: Widget + 'static>(&mut self, widget: W) -> WidgetHandle<W::Event> {
		self.scene.add_widget(widget, 0, TopBar::HEIGHT)
	}

	pub fn needs_render(&self) -> bool {
		self.scene.needs_render()
	}

	pub fn poll<Fd: AsFd>(&mut self, user_fds: &[Fd]) -> io::Result<Pollable> {
		// Wake up for whichever comes first: something in the scene, or the next key repeat.
		let timeout = match (self.scene.next_wakeup(), self.window.next_keyboard_repeat_wakeup()) {
			(Some(scene), Some(repeat)) => Some(scene.min(repeat)),
			(scene, repeat) => scene.or(repeat),
		};

		let fd = self.window.fd();
		let mut fds = vec![PollFd::new(&fd, PollFlags::POLLIN)];

		fds.extend(user_fds.iter().map(|f| PollFd::new(f, PollFlags::POLLIN)));

		let timeout = timeout.map(|t| t.as_micros().div_ceil(1000) as i32).unwrap_or(-1);

		let n_ready = poll(&mut fds, timeout)?;
		if n_ready == 0 {
			// Timed out. Nothing came in, but a key repeat may now be due.
			return Ok(match self.window.try_poll()? {
				Some((idx, ev)) => Pollable::WidgetEvent(idx, ev),
				None => Pollable::None,
			});
		}

		if fds[0].any().unwrap_or_default() {
			// We have a window event
			let window_event = self.window.poll(None)?;
			return Ok(match window_event {
				Some((idx, ev)) => Pollable::WidgetEvent(idx, ev),
				None => Pollable::None,
			});
		}

		// We have an event on a user supplied fd
		let first_triggered_fd = fds[1..]
			.iter()
			.position(|f| f.any().unwrap_or_default())
			.expect("failed to find any triggered fd");

		Ok(Pollable::UserFd(first_triggered_fd))
	}

	pub fn is_event_for(&self, id: u32) -> bool {
		self.window.is_event_for(id)
	}

	/// Handles an event that `is_event_for` claimed. The window turns the raw protocol event into an `AppEvent`
	/// (or swallows it, e.g. a lone buffer release), and the scene gets a look at it before it's returned to the caller.
	pub fn handle_event(&mut self, object_id: u32, event: &ContextEvent) -> io::Result<Option<AppEvent>> {
		let Some(app_event) = self.window.handle_event(object_id, event)? else {
			return Ok(None);
		};

		self.scene.handle_event(&app_event);
		// drain topbar events and handle drag internally
		while let Some(ev) = self.scene.poll() {
			if let Some(TopBarEvent::DragStarted(serial)) = self.top_bar.extract(&ev) {
				self.window.start_move(*serial)?;
			}
		}
		Ok(Some(app_event))
	}

	pub fn render(&mut self) -> io::Result<()> {
		if let Some(mut canvas) = self.window.canvas() {
			self.scene.render(&mut canvas);
			self.window.commit_frame()?;
		}

		Ok(())
	}
}

pub enum Pollable {
	None,
	WidgetEvent(u32, ContextEvent),
	UserFd(usize),
}
