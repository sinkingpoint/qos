use std::{
	cell::RefCell,
	io::{self, Cursor},
	os::unix::net::UnixStream,
	rc::Rc,
	sync::Arc,
	time::Duration,
};

use bytestruct::{Endian, ReadFromWithEndian};
use wayland::{
	buffer::ReleaseEvent,
	compositor::CreateSurfaceRequest,
	keyboard::{KeyMapEvent, KeyboardEvent, RepeatInfo},
	pointer::PointerEvent,
	qos_window_style_v1::{GetWindowShapeRequest, SetWindowCornerRadiusRequest},
	surface::{AttachRequest, CommitRequest, DamageRequest, FrameCallbackEvent, FrameRequest},
	types::WaylandPayload,
	xdg_surface::{AckConfigureRequest, ConfigureEvent, GetTopLevelSurfaceRequest},
	xdg_toplevel::{CloseEvent, MoveRequest},
	xdg_wm_base::GetXdgSurfaceRequest,
};

use crate::{
	buffer::DoubleBuffer,
	canvas::Canvas,
	context::{ContextEvent, WaylandContext},
};

pub struct Window {
	context: Rc<RefCell<WaylandContext>>,
	surface_id: u32,
	xdg_surface_id: u32,
	xdg_toplevel_id: u32,
	buffers: DoubleBuffer,
	frame_callback_id: u32,
	last_pointer_position: Option<(i32, i32)>,
	awaiting_frame: bool,
	awaiting_release: bool,
}

impl Window {
	pub fn new(width: i32, height: i32) -> io::Result<Self> {
		let ctx = WaylandContext::connect()?;
		Self::new_with_context(ctx, width, height)
	}

	pub fn new_with_context(ctx: Rc<RefCell<WaylandContext>>, width: i32, height: i32) -> io::Result<Self> {
		let mut context = ctx.borrow_mut();
		let surface_id = context.next_object_id.next();
		CreateSurfaceRequest { new_id: surface_id }
			.write_as_packet(context.globals.compositor.unwrap(), &context.conn.stream)?;

		let xdg_surface_id = context.next_object_id.next();
		GetXdgSurfaceRequest {
			new_id: xdg_surface_id,
			surface_id,
		}
		.write_as_packet(context.globals.xdg_wm_base.unwrap(), &context.conn.stream)?;

		let xdg_toplevel_id = context.next_object_id.next();
		GetTopLevelSurfaceRequest {
			new_id: xdg_toplevel_id,
		}
		.write_as_packet(xdg_surface_id, &context.conn.stream)?;

		if let Some(qos_window_style_v1) = context.globals.qos_window_style_v1 {
			let window_shape_id = context.next_object_id.next();
			GetWindowShapeRequest {
				new_id: window_shape_id,
				toplevel_id: xdg_toplevel_id,
			}
			.write_as_packet(qos_window_style_v1, &context.conn.stream)?;

			SetWindowCornerRadiusRequest { radius: 10 }.write_as_packet(window_shape_id, &context.conn.stream)?;
		}

		// Initial commit with no buffer: required by xdg_shell to signal that
		// setup is complete and prompt the compositor to send xdg_surface.configure.
		CommitRequest.write_as_packet(surface_id, &context.conn.stream)?;

		// Wait for xdg_surface.configure, then ack
		loop {
			let packet = context.conn.recv_packet()?;
			if packet.object_id == context.keyboard_id && packet.opcode == wayland::keyboard::KeyMapEvent::OPCODE {
				// Handle keymap immediately since the keyboard won't send any other events until we do
				let event = KeyMapEvent::read_from_with_endian(&mut Cursor::new(packet.payload), Endian::Little)?;
				let mut fds = context.conn.drain_fds();
				if fds.is_empty() {
					return Err(io::Error::other("Expected fd for keymap event"));
				}

				context
					.keyboard
					.load_configuration(fds.remove(0), event.size as usize)?;
				continue;
			}

			if packet.object_id == context.keyboard_id && packet.opcode == RepeatInfo::OPCODE {
				let event = RepeatInfo::read_from_with_endian(&mut Cursor::new(packet.payload), Endian::Little)?;
				context.keyboard.set_repeat_info(event);
				continue;
			}

			if packet.object_id == xdg_surface_id && packet.opcode == ConfigureEvent::OPCODE {
				let event = ConfigureEvent::read_from_with_endian(&mut Cursor::new(&packet.payload), Endian::Little)?;
				AckConfigureRequest { serial: event.serial }.write_as_packet(xdg_surface_id, &context.conn.stream)?;
				break;
			}
		}
		context.conn.drain_fds(); // discard any fds (e.g. keyboard keymap) arriving before poll loop
		let mut buffers = DoubleBuffer::new(&mut context, width, height)?;
		AttachRequest {
			buffer_id: buffers.id(),
			x: 0,
			y: 0,
		}
		.write_as_packet(surface_id, &context.conn.stream)?;
		CommitRequest.write_as_packet(surface_id, &context.conn.stream)?;
		let frame_callback_id = context.next_object_id.next();
		drop(context); // release mutable borrow before entering event loop
		buffers.swap();
		Ok(Self {
			surface_id,
			xdg_surface_id,
			xdg_toplevel_id,
			frame_callback_id,
			last_pointer_position: None,
			context: ctx,
			buffers,
			// We already committed an initial frame during setup, so wait for both
			// callback + release before advertising RenderReady.
			awaiting_frame: true,
			awaiting_release: true,
		})
	}

	pub fn next_keyboard_repeat_wakeup(&self) -> Option<Duration> {
		self.context.borrow().keyboard.next_repeat_key_time()
	}

	pub fn canvas(&mut self) -> Option<Canvas<'_>> {
		self.buffers.canvas()
	}

	pub fn start_move(&mut self, serial: u32) -> io::Result<()> {
		MoveRequest {
			serial,
			seat_id: self.context.borrow().globals.seat.unwrap(),
		}
		.write_as_packet(self.xdg_toplevel_id, &self.context.borrow().conn.stream)
	}

	pub fn is_event_for(&self, object_id: u32) -> bool {
		object_id == self.surface_id
			|| object_id == self.xdg_surface_id
			|| object_id == self.xdg_toplevel_id
			|| object_id == self.frame_callback_id
			|| self.buffers.all_ids().contains(&object_id)
	}

	pub fn poll(&mut self, timeout: Option<Duration>) -> io::Result<Option<(u32, ContextEvent)>> {
		self.context.borrow_mut().poll(timeout)
	}

	/// Like `poll`, but never waits: returns an event only if one is ready now.
	pub fn try_poll(&mut self) -> io::Result<Option<(u32, ContextEvent)>> {
		self.context.borrow_mut().try_poll()
	}

	pub fn fd(&self) -> Arc<UnixStream> {
		self.context.borrow().conn.stream.clone()
	}

	pub fn handle_event(&mut self, object_id: u32, event: &ContextEvent) -> io::Result<Option<AppEvent>> {
		if let ContextEvent::Pointer(pointer_event) = event {
			match pointer_event {
				PointerEvent::Enter(event) => {
					self.last_pointer_position = Some((event.x / 256, event.y / 256));
				}
				PointerEvent::Leave(_) => {
					self.last_pointer_position = None;
				}
				PointerEvent::Move(event) => {
					self.last_pointer_position = Some((event.x / 256, event.y / 256));
					return Ok(Some(AppEvent::PointerMotion {
						x: event.x / 256,
						y: event.y / 256,
					}));
				}
				PointerEvent::Button(event) => {
					return Ok(Some(AppEvent::PointerButton {
						button: event.button,
						pressed: event.state != 0,
						x: self.last_pointer_position.map(|(x, _)| x).unwrap_or(-1),
						y: self.last_pointer_position.map(|(_, y)| y).unwrap_or(-1),
						serial: event.serial,
					}));
				}
				_ => {}
			}
		} else if let ContextEvent::Keyboard(keyboard_event, resolved_keysym) = event {
			if let KeyboardEvent::Key(event) = keyboard_event {
				return Ok(Some(AppEvent::Keyboard {
					keycode: event.key,
					pressed: event.state != 0,
					keysym: *resolved_keysym,
				}));
			}
		} else if matches!(event, ContextEvent::Unknown { opcode: ConfigureEvent::OPCODE, .. } if object_id == self.xdg_surface_id)
			&& let ContextEvent::Unknown { payload, .. } = event
		{
			let configure = ConfigureEvent::read_from_with_endian(&mut Cursor::new(&payload), Endian::Little)?;
			AckConfigureRequest {
				serial: configure.serial,
			}
			.write_as_packet(self.xdg_surface_id, &self.context.borrow().conn.stream)?;
		} else if matches!(event, ContextEvent::Unknown { opcode: CloseEvent::OPCODE, .. } if object_id == self.xdg_toplevel_id)
		{
			return Ok(Some(AppEvent::Close));
		} else if matches!(event, ContextEvent::Unknown { opcode: FrameCallbackEvent::OPCODE, .. } if object_id == self.frame_callback_id)
		{
			if self.awaiting_frame {
				self.awaiting_frame = false;
			}
			if !self.awaiting_frame && !self.awaiting_release {
				return Ok(Some(AppEvent::RenderReady));
			}
		} else if matches!(event, ContextEvent::Unknown { opcode: ReleaseEvent::OPCODE, .. } if self.buffers.all_ids().contains(&object_id))
		{
			self.buffers.release(object_id);
			if self.awaiting_release {
				self.awaiting_release = false;
			}
			if !self.awaiting_frame && !self.awaiting_release {
				return Ok(Some(AppEvent::RenderReady));
			}
		}
		Ok(None)
	}

	pub fn commit_frame(&mut self) -> io::Result<()> {
		FrameRequest {
			callback_id: self.frame_callback_id,
		}
		.write_as_packet(self.surface_id, &self.context.borrow().conn.stream)?;
		AttachRequest {
			buffer_id: self.buffers.id(),
			x: 0,
			y: 0,
		}
		.write_as_packet(self.surface_id, &self.context.borrow().conn.stream)?;
		for damage in self.buffers.current_buffer().drain_damage() {
			DamageRequest {
				x: damage.x,
				y: damage.y,
				width: damage.width,
				height: damage.height,
			}
			.write_as_packet(self.surface_id, &self.context.borrow().conn.stream)?;
		}
		CommitRequest.write_as_packet(self.surface_id, &self.context.borrow().conn.stream)?;
		self.buffers.swap();
		self.awaiting_frame = true;
		self.awaiting_release = true;
		Ok(())
	}
}

#[derive(Clone, Debug)]
pub enum AppEvent {
	RenderReady,
	Keyboard {
		keycode: u32,
		pressed: bool,
		keysym: Option<crate::xkb::KeySym>,
	},
	PointerMotion {
		x: i32,
		y: i32,
	},
	PointerButton {
		button: u32,
		pressed: bool,
		serial: u32,
		x: i32,
		y: i32,
	},
	Resize {
		width: i32,
		height: i32,
	},
	Focus,
	Unfocus,
	Close,
}

impl TryFrom<PointerEvent> for AppEvent {
	type Error = ();

	fn try_from(event: PointerEvent) -> Result<Self, Self::Error> {
		match event {
			PointerEvent::Move(event) => Ok(AppEvent::PointerMotion {
				x: event.x / 256,
				y: event.y / 256,
			}),
			PointerEvent::Button(event) => Ok(AppEvent::PointerButton {
				button: event.button,
				pressed: event.state != 0,
				serial: event.serial,
				x: 0,
				y: 0,
			}),
			_ => Err(()),
		}
	}
}
