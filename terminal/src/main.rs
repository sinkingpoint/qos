use std::{
	collections::VecDeque,
	ffi::CString,
	os::{fd::AsRawFd, unix::ffi::OsStrExt},
	sync::{Arc, Mutex},
};

use nix::{
	pty::forkpty,
	unistd::{execve, write},
};
use qui::{
	Pollable, ScrollView,
	font::{BdfFont, Font},
};

use crate::view::{Terminal, TerminalState};

mod view;

fn main() {
	let user = auth::User::current().ok().flatten();
	let shell = match &user {
		Some(user) => CString::new(user.shell.as_os_str().as_bytes()).expect("shell path contains a NUL byte"),
		None => c"/bin/qsh".to_owned(),
	};

	// Build the child's environment before forking, so the child only has to exec.
	// TERM is vt100 because that's the most escape handling programs will assume we support.
	let mut env = vec![c"PATH=/bin".to_owned(), c"TERM=vt100".to_owned()];
	if let Some(user) = &user {
		let mut home = b"HOME=".to_vec();
		home.extend_from_slice(user.home.as_os_str().as_bytes());
		env.push(CString::new(home).expect("home path contains a NUL byte"));
	}

	let pty = unsafe { forkpty(None, None) }.expect("failed to fork pty");
	if pty.fork_result.is_child() {
		execve(&shell, &[c"qsh"], &env).expect("failed to exec qsh");
	}

	let font = BdfFont::from_bdf_data(include_bytes!("../assets/ter-u16n.bdf")).expect("failed to load font");
	let (char_width, char_height) = font.measure_text("a");
	let requested_width = char_width * 80;
	let requested_height = char_height * 24;

	let mut app = qui::App::new("qsh".to_string(), requested_width, requested_height).expect("failed to create app");
	let mut render_ready = false;
	let state = Arc::new(Mutex::new(TerminalState::new(80, 24)));
	let terminal = Terminal::new(Arc::clone(&state));
	app.set_content(ScrollView::new(terminal));
	app.render().expect("failed to render app");

	let read_fd = pty.master.as_raw_fd();

	loop {
		match app.poll(&[&pty.master]).expect("failed to poll app events") {
			Pollable::None => {}
			Pollable::UserFd(_) => {
				let mut input_buf = [0u8; 1024];
				let n = match nix::unistd::read(read_fd, &mut input_buf) {
					Ok(n) => n,
					Err(_) => {
						break;
					}
				};
				if n == 0 {
					break; // EOF
				}
				let input = &input_buf[..n];
				state.lock().unwrap().handle_input(input);
			}
			Pollable::WidgetEvent(object_id, event) => {
				if !app.is_event_for(object_id) {
					eprintln!("[terminal] unclaimed event for object {}: {:?}", object_id, event);
					continue;
				}

				// The window may swallow the event (e.g. a buffer release while still waiting on the frame callback).
				let Some(app_event) = app.handle_event(object_id, &event).expect("failed to handle app event") else {
					continue;
				};

				match app_event {
					qui::AppEvent::Keyboard {
						#[allow(unused_variables)]
						keycode,
						pressed,
						keysym,
					} if pressed
						&& let Some(keysym) = keysym
						&& let Some(keycode) = keysym.to_utf32() =>
					{
						let mut c = char::from_u32(keycode).unwrap_or('\0');
						if keycode == 0x08 {
							c = '\u{7f}'; // Backspace should send DEL for terminal compatibility.
						}
						let mut bytes = [0u8; 4];
						let len = c.encode_utf8(&mut bytes).len();
						write(pty.master.as_raw_fd(), &bytes[..len]).expect("failed to write to pty master");
					}
					qui::AppEvent::RenderReady => {
						render_ready = true;
					}
					qui::AppEvent::Close => break,
					_ => {}
				}
			}
		}

		if app.needs_render() && render_ready {
			app.render().expect("failed to render app");
			render_ready = false;
		}
	}
}

struct UTF8Decoder {
	buffer: VecDeque<u8>,
}

impl UTF8Decoder {
	fn new() -> Self {
		Self {
			buffer: VecDeque::new(),
		}
	}

	fn push_bytes(&mut self, bytes: &[u8]) {
		self.buffer.extend(bytes);
	}

	fn next_char(&mut self) -> Option<char> {
		let bytes: Vec<u8> = self.buffer.iter().take(4).cloned().collect();
		let max_len = bytes.len().min(4);
		for len in 1..=max_len {
			if let Ok(s) = std::str::from_utf8(&bytes[..len])
				&& let Some(c) = s.chars().next()
			{
				for _ in 0..len {
					self.buffer.pop_front();
				}
				return Some(c);
			}
		}
		None
	}

	fn next_byte(&mut self) -> Option<u8> {
		self.buffer.pop_front()
	}

	fn peek_next_byte(&self) -> Option<u8> {
		self.buffer.front().cloned()
	}
}
