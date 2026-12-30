use std::{
	cell::RefCell,
	collections::VecDeque,
	env,
	io::{self, Cursor},
	os::{fd::OwnedFd, unix::net::UnixStream},
	rc::Rc,
	time::Duration,
};

use bytestruct::{Endian, ReadFromWithEndian};
use wayland::{
	connection::WaylandConnection,
	display::{GetRegistryRequest, SyncRequest, WL_DISPLAY_OBJECT_ID},
	keyboard::{KeyboardEvent, RepeatInfo},
	output::ModeEvent,
	pointer::PointerEvent,
	registry::{BindRequest, GlobalEvent},
	seat::{GetKeyboardRequest, GetPointerRequest},
	types::{WaylandEncodedString, WaylandPayload},
	xdg_wm_base::{PongRequest, XdgWmBaseEvent},
};

use crate::keyboard::Keyboard;

pub struct WaylandContext {
	pub(crate) conn: WaylandConnection,
	pub(crate) globals: BoundGlobals,
	pub(crate) pointer_id: u32,
	pub(crate) keyboard_id: u32,
	pub(crate) next_object_id: ObjectId,
	pub(crate) keyboard: Keyboard,
	fds: VecDeque<OwnedFd>,
	events: VecDeque<(u32, ContextEvent)>,
	keyboard_focus: Option<u32>,
	mouse_focus: Option<u32>,
	last_mouse_surface: Option<u32>,
}

/// wl_output.mode's flag for the output's current mode, as opposed to one it merely supports.
const OUTPUT_MODE_CURRENT: u32 = 0x1;

impl WaylandContext {
	/// The size of the output in pixels, if the compositor advertised one. With several outputs, this is the first.
	pub fn output_size(&self) -> Option<(i32, i32)> {
		self.globals.output_size
	}

	pub fn connect() -> io::Result<Rc<RefCell<Self>>> {
		let uid = 0;
		let runtime_dir = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{}", uid));
		let display = env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "0".to_string());
		let socket_path = if display.starts_with("/") {
			display
		} else {
			format!("{}/{}", runtime_dir, display)
		};

		let socket = UnixStream::connect(&socket_path)
			.map_err(|i| io::Error::new(i.kind(), format!("failed to connect to socket {}: {}", socket_path, i)))?;
		let mut conn = WaylandConnection::new(socket);
		let registry_id: u32 = 2;
		let mut next_obj_id = ObjectId(3);
		GetRegistryRequest { registry_id }.write_as_packet(WL_DISPLAY_OBJECT_ID, &conn.stream)?;

		let globals = bind_globals(&mut conn, registry_id, &mut next_obj_id)?;
		let seat_id = globals.seat.ok_or_else(|| io::Error::other("no wl_seat advertised"))?;

		// wl_seat.get_pointer
		let pointer_id = next_obj_id.next();
		GetPointerRequest { new_id: pointer_id }.write_as_packet(seat_id, &conn.stream)?;

		let keyboard_id = next_obj_id.next();
		GetKeyboardRequest { new_id: keyboard_id }.write_as_packet(seat_id, &conn.stream)?;

		Ok(Rc::new(RefCell::new(Self {
			conn,
			globals,
			pointer_id,
			keyboard_id,
			next_object_id: next_obj_id,
			fds: VecDeque::new(),
			events: VecDeque::new(),
			keyboard_focus: None,
			mouse_focus: None,
			last_mouse_surface: None,
			keyboard: Keyboard::new(),
		})))
	}

	pub fn poll(&mut self, timeout: Option<Duration>) -> io::Result<Option<(u32, ContextEvent)>> {
		if let Some(item) = self.try_poll()? {
			return Ok(Some(item));
		}
		// No data in queues and nothing on socket — block until data arrives.
		let Some(packet) = self.conn.recv_packet_timeout(timeout)? else {
			return Ok(None);
		};

		self.route_packet(packet)?;
		self.try_poll()
	}

	/// Non-blocking variant: returns `None` if no event is ready right now.
	pub fn try_poll(&mut self) -> io::Result<Option<(u32, ContextEvent)>> {
		if let Some(event) = self.events.pop_front() {
			return Ok(Some(event));
		}

		// Repeats go to the focused surface, like real key events, so that windows recognise them as theirs.
		if let Some(focus) = self.keyboard_focus
			&& let Some(time) = self.keyboard.next_repeat_key_time()
			&& let Some((held_keycode, held_keysym)) = self.keyboard.held_key()
			&& time.is_zero()
		{
			self.keyboard.update_repeat_time();
			return Ok(Some((
				focus,
				ContextEvent::Keyboard(
					KeyboardEvent::Key(wayland::keyboard::KeyEvent {
						serial: 0,
						time: 0,
						key: held_keycode,
						state: 1,
					}),
					held_keysym,
				),
			)));
		}

		Ok(None)
	}

	fn route_packet(&mut self, packet: wayland::types::WaylandPacket) -> io::Result<()> {
		self.fds.extend(self.conn.drain_fds());
		if packet.object_id == self.keyboard_id
			&& let Some(event) = KeyboardEvent::parse(packet.opcode, &packet.payload, &mut self.fds)
		{
			let mut resolved_keysym = None;
			match &event {
				KeyboardEvent::KeyMap(_) => {} // fd already consumed by parse, nothing to route
				KeyboardEvent::Enter(e) => self.keyboard_focus = Some(e.surface_id),
				KeyboardEvent::Key(e) => {
					resolved_keysym = self.keyboard.handle_event(e.key, e.state == 1);
				}
				KeyboardEvent::Modifiers(e) => {
					self.keyboard.set_raw_modifiers(e.depressed, e.latched, e.locked);
				}
				KeyboardEvent::Repeat(r) => {
					self.keyboard.set_repeat_info(RepeatInfo {
						rate: r.rate,
						delay: r.delay,
					});
				}
				KeyboardEvent::Leave(_) => {
					self.keyboard_focus = None;
					self.keyboard.clear_held_key();
				}
			}

			if let Some(focus) = self.keyboard_focus {
				self.events
					.push_back((focus, ContextEvent::Keyboard(event, resolved_keysym)));
			}
		} else if packet.object_id == self.pointer_id
			&& let Some(event) = PointerEvent::parse(packet.opcode, &packet.payload, &mut self.fds)
		{
			match &event {
				PointerEvent::Enter(e) => {
					self.mouse_focus = Some(e.surface_id);
					self.last_mouse_surface = Some(e.surface_id);
				}
				PointerEvent::Leave(_) => {
					self.mouse_focus = None;
				}
				_ => {}
			}

			// Motion events require active focus; button events are routed to the
			// last entered surface so releases aren't dropped after a Leave.
			let route_to = match &event {
				PointerEvent::Button(_) | PointerEvent::Leave(_) => self.mouse_focus.or(self.last_mouse_surface),
				_ => self.mouse_focus,
			};
			if let Some(focus) = route_to {
				self.events.push_back((focus, ContextEvent::Pointer(event)));
			}
		} else if packet.object_id == self.globals.xdg_wm_base.unwrap()
			&& let Some(event) = XdgWmBaseEvent::parse(packet.opcode, &packet.payload, &mut self.fds)
		{
			let XdgWmBaseEvent::Ping(ping_event) = event;
			PongRequest {
				callback_id: ping_event.callback_id,
			}
			.write_as_packet(self.globals.xdg_wm_base.unwrap(), &self.conn.stream)?;
		} else {
			self.events.push_back((
				packet.object_id,
				ContextEvent::Unknown {
					opcode: packet.opcode,
					payload: packet.payload,
				},
			));
		}
		Ok(())
	}
}

#[derive(Debug, Default)]
pub struct BoundGlobals {
	pub compositor: Option<u32>,
	pub shm: Option<u32>,
	pub xdg_wm_base: Option<u32>,
	pub seat: Option<u32>,
	pub zwlr_layer_shell_v1: Option<u32>,
	pub qos_window_style_v1: Option<u32>,
	pub output: Option<u32>,
	pub output_size: Option<(i32, i32)>,
}

pub struct ObjectId(u32);
impl ObjectId {
	pub fn next(&mut self) -> u32 {
		let id = self.0;
		self.0 += 1;
		id
	}
}

fn get_globals(
	conn: &mut WaylandConnection,
	registry_id: u32,
	callback_id: u32,
) -> io::Result<Vec<(u32, String, u32)>> {
	let mut globals: Vec<(u32, String, u32)> = Vec::new();
	loop {
		let packet = conn.recv_packet()?;
		if packet.object_id == callback_id && packet.opcode == 0 {
			break;
		} else if packet.object_id == registry_id && packet.opcode == GlobalEvent::OPCODE {
			let event = GlobalEvent::read_from_with_endian(&mut Cursor::new(&packet.payload), Endian::Little)?;
			globals.push((event.name, event.interface.0, event.version));
		}
	}
	Ok(globals)
}

fn bind_globals(
	conn: &mut WaylandConnection,
	registry_id: u32,
	next_object_id: &mut ObjectId,
) -> io::Result<BoundGlobals> {
	let callback_id = next_object_id.next();
	SyncRequest { callback_id }.write_as_packet(WL_DISPLAY_OBJECT_ID, &conn.stream)?;

	let globals = get_globals(conn, registry_id, callback_id)?;
	let mut bound = BoundGlobals::default();

	for (name, iface, version) in &globals {
		let bind_version = match iface.as_str() {
			"wl_compositor" | "wl_shm" | "xdg_wm_base" | "wl_seat" | "zwlr_layer_shell_v1" | "qos_window_style_v1" => {
				*version
			}
			// Only the first output: everything else assumes there's one. TODO: support multiple outputs.
			"wl_output" if bound.output.is_none() => *version,
			_ => continue,
		};
		let id = next_object_id.next();
		BindRequest {
			name: *name,
			interface: WaylandEncodedString(iface.clone()),
			version: bind_version,
			new_id: id,
		}
		.write_as_packet(registry_id, &conn.stream)?;

		match iface.as_str() {
			"wl_compositor" => bound.compositor = Some(id),
			"wl_shm" => bound.shm = Some(id),
			"xdg_wm_base" => bound.xdg_wm_base = Some(id),
			"wl_seat" => bound.seat = Some(id),
			"zwlr_layer_shell_v1" => bound.zwlr_layer_shell_v1 = Some(id),
			"qos_window_style_v1" => bound.qos_window_style_v1 = Some(id),
			"wl_output" => bound.output = Some(id),
			_ => {}
		}
	}

	// The output describes itself in events straight after the bind. Wait for them, so its size is known up front.
	if let Some(output_id) = bound.output {
		let callback_id = next_object_id.next();
		SyncRequest { callback_id }.write_as_packet(WL_DISPLAY_OBJECT_ID, &conn.stream)?;
		loop {
			let packet = conn.recv_packet()?;
			if packet.object_id == callback_id {
				break;
			}

			if packet.object_id == output_id && packet.opcode == ModeEvent::OPCODE {
				let mode = ModeEvent::read_from_with_endian(&mut Cursor::new(&packet.payload), Endian::Little)?;
				// Outputs can list modes they support but aren't using. Prefer the current one.
				if mode.flags & OUTPUT_MODE_CURRENT != 0 || bound.output_size.is_none() {
					bound.output_size = Some((mode.width, mode.height));
				}
			}
		}
	}

	Ok(bound)
}

#[derive(Debug)]
pub enum ContextEvent {
	Keyboard(KeyboardEvent, Option<crate::xkb::KeySym>),
	Pointer(PointerEvent),
	Unknown { opcode: u16, payload: Vec<u8> },
}
