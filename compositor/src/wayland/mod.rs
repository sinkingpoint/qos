mod display;
#[macro_use]
mod macros;
mod buffer;
mod compositor;
mod keyboard;
mod layout;
mod output;
mod pointer;
mod qos_desktop_shell_v1;
mod qos_window_style_v1;
mod registry;
mod seat;
mod shm;
mod surface;
mod types;
mod xdg_surface;
mod xdg_toplevel;
mod xdg_wm_base;
mod zwlr_layer_shell_v1;

use std::{cell::RefCell, collections::HashMap, fs::File, io::BufWriter, mem::take, rc::Rc};

use bytestruct::{Endian, WriteToWithEndian};
pub use output::DisplayGeometry;
pub use types::WaylandPacket;
use wayland::{
	display::{ErrorEvent, WL_DISPLAY_OBJECT_ID},
	qos_desktop_shell_v1::{
		ERROR_ALREADY_BOUND, PressedEvent, ReleasedEvent, WINDOW_FLAG_ACTIVE, WindowContentDoneEvent,
		WindowContentsEvent, WindowMetaDataDoneEvent, WindowMetaDataEvent,
	},
	types::{WaylandEncodedString, WaylandPayload, WithFd},
};

use crate::{
	VideoBuffer,
	cursor::CursorEvent,
	events::wayland::WaylandEvent,
	keyboard::KeyEvent,
	wayland::{
		layout::Rectangle,
		pointer::{ButtonCode, ButtonEvent, ButtonState},
		qos_desktop_shell_v1::ShortcutTriggers,
		types::{Client, SubsystemType},
	},
};

struct SceneEntry {
	client_id: u32,
	surface_id: u32,
	/// The window's id for the desktop shell, unique across clients. Only top-levels have one: layer surfaces aren't
	/// windows. A window that's unmapped and mapped again gets a new entry, so a new id.
	window_id: Option<u32>,
	x: i32,
	y: i32,
	layer: LayerRequest,
}

pub struct WaylandCompositor {
	pub layout: Rc<RefCell<Box<dyn layout::Layout>>>,
	pub clients: HashMap<u32, types::Client>,
	pub display_geometry: DisplayGeometry,
	pub hovered_window: Option<(u32, u32)>,
	pub active_window: Option<(u32, u32)>,
	pub keyboard: crate::keyboard::Keyboard,
	pub serial: u32,
	pub bound_shell_client_id: Option<u32>,
	scene: Vec<SceneEntry>,
	global_damage: Vec<Rectangle>,
	window_ids: WindowIds,
	armed_shortcut: Option<(u32, u32)>,
}

impl WaylandCompositor {
	pub fn new(display_geometry: DisplayGeometry) -> Self {
		Self {
			layout: Rc::new(RefCell::new(Box::new(layout::FloatingLayout::new(
				display_geometry.clone(),
			)))),
			clients: HashMap::new(),
			display_geometry,
			hovered_window: None,
			active_window: None,
			keyboard: crate::keyboard::Keyboard::new(),
			serial: 1,
			scene: Vec::new(),
			global_damage: Vec::new(),
			bound_shell_client_id: None,
			window_ids: WindowIds(0),
			armed_shortcut: None,
		}
	}

	pub fn handle_client_disconnect(&mut self, client_id: u32) {
		// Find every window that belonged to the client and mark it damaged.
		if let Some(client) = self.clients.get(&client_id) {
			for entry in self.scene.iter().filter(|e| e.client_id == client_id) {
				if let Some((w, h)) = client.surface_size(entry.surface_id) {
					self.global_damage.push(Rectangle::new(entry.x, entry.y, w, h));
				}
			}
		}

		if self.bound_shell_client_id == Some(client_id) {
			self.bound_shell_client_id = None;
		}

		self.clients.remove(&client_id);
		self.scene.retain(|entry| entry.client_id != client_id);
		if let Some((hovered_client_id, _)) = self.hovered_window
			&& hovered_client_id == client_id
		{
			self.hovered_window = None;
		}
		if let Some((active_client_id, _)) = self.active_window
			&& active_client_id == client_id
		{
			self.active_window = None;
		}
	}

	pub fn repaint(&mut self, framebuffer: &mut VideoBuffer) {
		for entry in &self.scene {
			if let Some(client) = self.clients.get_mut(&entry.client_id) {
				client.update_surface_cache(entry.surface_id);
			}
		}

		let mut damage = Vec::new();
		for entry in &self.scene {
			if let Some(client) = self.clients.get_mut(&entry.client_id)
				&& let Some(SubsystemType::Surface(s)) = client.objects.get_mut(&entry.surface_id)
			{
				damage.extend(
					take(&mut s.attached_damage)
						.iter()
						.map(|r| r.translate(entry.x, entry.y)),
				);
			}
		}

		damage.append(&mut take(&mut self.global_damage));

		for rect in damage {
			framebuffer.clear_rect(rect.x, rect.y, rect.width as u32, rect.height as u32, 0xFFFFFFFF);
			for entry in &self.scene {
				if let Some(client) = self.clients.get_mut(&entry.client_id) {
					client.blit_surface(entry.surface_id, entry.x, entry.y, Some(rect), framebuffer);
				}
			}
		}

		for entry in &self.scene {
			if let Some(client) = self.clients.get_mut(&entry.client_id) {
				client.send_frame_callbacks(entry.surface_id);
			}
		}
	}

	fn handle_shortcut(&mut self, event: KeyEvent) -> bool {
		let Some(client) = self.bound_shell_client_id.and_then(|id| self.clients.get(&id)) else {
			self.armed_shortcut = None;
			return false;
		};

		match event {
			KeyEvent::KeyPress(code) => {
				self.armed_shortcut = None;
				let keycode = u16::from(code) as u32;
				let matched = client.objects.iter().find_map(|(id, obj)| match obj {
					SubsystemType::QosDesktopShellV1Shortcut(s)
						if s.keycode == keycode && s.modifiers == self.keyboard.depressed =>
					{
						Some((*id, s.triggers))
					}
					_ => None,
				});

				let Some((shortcut_id, triggers)) = matched else {
					return false;
				};

				if triggers.contains(ShortcutTriggers::RELEASE) {
					self.armed_shortcut = Some((shortcut_id, keycode));
				}

				if triggers.contains(ShortcutTriggers::PRESS) {
					send_shortcut_event(client, shortcut_id, &PressedEvent);
					return true;
				}

				false
			}
			KeyEvent::KeyRelease(code) => {
				let keycode = u16::from(code) as u32;
				if let Some((shortcut_id, armed_keycode)) = self.armed_shortcut
					&& armed_keycode == keycode
				{
					self.armed_shortcut = None;
					if let Some(SubsystemType::QosDesktopShellV1Shortcut(_)) = client.objects.get(&shortcut_id) {
						send_shortcut_event(client, shortcut_id, &ReleasedEvent);
					}
				}
				false
			}
			KeyEvent::KeyRepeat(_) => false,
		}
	}

	pub fn handle_key_event(&mut self, event: KeyEvent) {
		self.keyboard.handle_input(event);
		if self.handle_shortcut(event) {
			return;
		}

		if let Some((client_id, _)) = self.active_window
			&& let Some(client) = self.clients.get_mut(&client_id)
		{
			client.handle_key_event(self.serial, event, &self.keyboard).ok();
			self.serial += 1;
		}
	}

	pub fn handle_cursor_event(&mut self, event: CursorEvent) {
		match event {
			CursorEvent::Move(x, y) => {
				let dragging_window = self
					.clients
					.iter()
					.find(|(_, client)| client.dragging.is_some())
					.map(|(client_id, _)| *client_id);

				if let Some(dragging_window_id) = dragging_window {
					let mut dragged_surface = None;
					let mut dragged_surface_position: Option<(i32, i32)> = None;
					let mut surface_size: Option<(i32, i32)> = None;
					if let Some(client) = self.clients.get_mut(&dragging_window_id) {
						client.handle_drag(x, y).unwrap();
						if let Some(dragged_surface_id) = client.dragging_surface_id() {
							dragged_surface = Some(dragged_surface_id);
							dragged_surface_position = client.surface_origin(dragged_surface_id);
							surface_size = client.surface_size(dragged_surface_id);
						}
					}

					if let Some((surface_x, surface_y)) = dragged_surface_position
						&& let Some(surface_id) = dragged_surface
						&& let Some(size) = surface_size
						&& let Some(entry) = self
							.scene
							.iter_mut()
							.find(|entry| entry.client_id == dragging_window_id && entry.surface_id == surface_id)
					{
						self.global_damage
							.push(Rectangle::new(entry.x, entry.y, size.0, size.1));
						self.global_damage
							.push(Rectangle::new(surface_x, surface_y, size.0, size.1));
						entry.x = surface_x;
						entry.y = surface_y;
					}
					return;
				}

				let hovered_window = self
					.clients
					.iter()
					.find_map(|(client_id, client)| client.surface_at(x, y).map(|surface_id| (*client_id, surface_id)));

				if hovered_window != self.hovered_window {
					if let Some((prev_client_id, prev_surface_id)) = self.hovered_window
						&& let Some(prev_client) = self.clients.get_mut(&prev_client_id)
					{
						prev_client.send_leave_event(self.serial, prev_surface_id).ok();
						self.serial += 1;
					}

					if let Some((new_client_id, new_surface_id)) = hovered_window
						&& let Some(new_client) = self.clients.get_mut(&new_client_id)
					{
						new_client.send_enter_event(self.serial, new_surface_id, x, y).ok();
						self.serial += 1;
					}

					self.hovered_window = hovered_window;
				}

				if let Some((client_id, surface_id)) = self.hovered_window
					&& let Some(client) = self.clients.get_mut(&client_id)
				{
					client.send_move_event(surface_id, x, y).ok();
				}
			}
			CursorEvent::ButtonDown(button) => {
				self.armed_shortcut = None;
				if let Some((client_id, _)) = self.hovered_window
					&& let Some(client) = self.clients.get_mut(&client_id)
				{
					let button = ButtonCode::try_from(button).unwrap_or(ButtonCode::Left);
					let time = nix::time::clock_gettime(nix::time::ClockId::CLOCK_MONOTONIC).expect("clock");
					let ms = time.tv_sec() * 1000 + time.tv_nsec() / 1_000_000;
					let button_event = ButtonEvent {
						serial: self.serial,
						time: ms as u32,
						button: u32::from(button),
						state: u32::from(ButtonState::Pressed),
					};
					client.send_button_event(button_event).ok();

					// Move the focus to the clicked window
					if self.active_window != self.hovered_window {
						if let Some((prev_client_id, prev_surface_id)) = self.active_window
							&& let Some(prev_client) = self.clients.get_mut(&prev_client_id)
						{
							prev_client.handle_focus_leave(self.serial, prev_surface_id).ok();
							self.serial += 1;
						}

						if let Some((new_client_id, new_surface_id)) = self.hovered_window
							&& let Some(new_client) = self.clients.get_mut(&new_client_id)
						{
							new_client
								.handle_focus_enter(self.serial, new_surface_id, &self.keyboard)
								.ok();
							self.serial += 1;
						}

						self.active_window = self.hovered_window;
					}
				}
			}
			CursorEvent::ButtonUp(button) => {
				let dragging_window = self
					.clients
					.iter()
					.find(|(_, client)| client.dragging.is_some())
					.map(|(client_id, _)| *client_id);

				if let Some(dragging_window_id) = dragging_window
					&& let Some(client) = self.clients.get_mut(&dragging_window_id)
				{
					client.end_drag();
				}

				if let Some((client_id, _)) = self.hovered_window
					&& let Some(client) = self.clients.get_mut(&client_id)
				{
					let button = ButtonCode::try_from(button).unwrap_or(ButtonCode::Left);
					let time = nix::time::clock_gettime(nix::time::ClockId::CLOCK_MONOTONIC).expect("clock");
					let ms = time.tv_sec() * 1000 + time.tv_nsec() / 1_000_000;
					let button_event = ButtonEvent {
						serial: self.serial,
						time: ms as u32,
						button: u32::from(button),
						state: u32::from(ButtonState::Released),
					};
					client.send_button_event(button_event).ok();
				}
			}
		}
	}

	pub fn handle_event(&mut self, event: WaylandEvent) {
		let client = self
			.clients
			.entry(event.client_id)
			.or_insert_with(|| Client::new(event.client.clone(), self.display_geometry.clone(), self.layout.clone()));
		match client.handle_event(event.packet, event.fds) {
			Ok(Some(CompositorClientEvent::NewWindow(surface_id, x, y, layer))) => {
				let z_index = self.scene.iter().filter(|entry| entry.layer <= layer).count();
				self.scene.insert(
					z_index,
					SceneEntry {
						client_id: event.client_id,
						surface_id,
						// Top-levels come with no layer. Layer surfaces always have one, and aren't windows.
						window_id: (layer == LayerRequest::Unset).then(|| self.window_ids.next()),
						x,
						y,
						layer,
					},
				);
			}
			Ok(Some(CompositorClientEvent::CloseWindow(surface_id))) => {
				// Mark the old window as damaged so we remove it.
				if let Some(entry) = self
					.scene
					.iter()
					.find(|e| e.client_id == event.client_id && e.surface_id == surface_id)
					&& let Some((w, h)) = client.surface_size(entry.surface_id)
				{
					self.global_damage.push(Rectangle::new(entry.x, entry.y, w, h));
				}

				self.scene
					.retain(|entry| !(entry.client_id == event.client_id && entry.surface_id == surface_id));
			}
			Ok(Some(CompositorClientEvent::NewShellRegister(shell_id))) => {
				if self.bound_shell_client_id.is_none() {
					self.bound_shell_client_id = Some(event.client_id);
				} else {
					// Fuck em.
					disconnect_with_error(
						event.client_id,
						client,
						shell_id,
						ERROR_ALREADY_BOUND,
						"the desktop shell is already bound".to_string(),
					);
				}
			}
			Ok(Some(CompositorClientEvent::GetWindowMetaData(shell_id))) => {
				let connection = client.connection.clone();

				for entry in self.scene.iter() {
					let Some(window_id) = entry.window_id else { continue };
					let Some(owner) = self.clients.get(&entry.client_id) else {
						continue;
					};
					let Some(top_level) = owner.top_level_for_surface(entry.surface_id) else {
						continue;
					};

					let (width, height) = owner.surface_size(entry.surface_id).unwrap_or((0, 0));
					let corner_radius = owner
						.window_style_for_surface(entry.surface_id)
						.unwrap_or_default()
						.corner_radius;
					// active_window holds the top-level's object id, not its surface's.
					let active = self.active_window.is_some_and(|(client_id, top_level_id)| {
						client_id == entry.client_id
							&& owner.derive_surface_id_from_top_level_id(top_level_id) == Some(entry.surface_id)
					});

					let event = WindowMetaDataEvent {
						window_id,
						title: WaylandEncodedString(top_level.title.clone().unwrap_or_default()),
						// TODO: the compositor doesn't keep xdg_toplevel.set_app_id yet.
						app_id: WaylandEncodedString(String::new()),
						x: entry.x,
						y: entry.y,
						width,
						height,
						corner_radius,
						flags: if active { WINDOW_FLAG_ACTIVE } else { 0 },
					};
					if let Err(e) = event.write_as_packet(shell_id, &connection) {
						eprintln!("Wayland: failed to send window metadata to the shell: {}", e);
					}
				}

				if let Err(e) = WindowMetaDataDoneEvent.write_as_packet(shell_id, &connection) {
					eprintln!("Wayland: failed to send window metadata to the shell: {}", e);
				}
			}
			Ok(Some(CompositorClientEvent::GetWindowContents(shell_id))) => {
				// As for the metadata: finish with `client` before looking through every client.
				let connection = client.connection.clone();

				'outer: for entry in self.scene.iter() {
					let Some(window_id) = entry.window_id else { continue };
					let Some(owner) = self.clients.get(&entry.client_id) else {
						continue;
					};
					let Some(SubsystemType::Surface(surface)) = owner.objects.get(&entry.surface_id) else {
						continue;
					};

					// Windows that haven't drawn anything yet have no contents to send. The shell still has their
					// metadata, and can draw a placeholder.
					if surface.cached_width <= 0 || surface.cached_height <= 0 || surface.cached_pixels.is_empty() {
						continue;
					}

					// The cache is a straight copy of the client's last buffer, so it's in that buffer's format, with
					// its rows packed tightly.
					let format = surface
						.attached_buffer
						.and_then(|(buffer_id, _, _)| match owner.objects.get(&buffer_id) {
							Some(SubsystemType::Buffer(buffer)) => Some(buffer.format),
							_ => None,
						})
						.unwrap_or(SHM_FORMAT_ARGB8888);

					let contents = WindowContentsEvent {
						window_id,
						width: surface.cached_width,
						height: surface.cached_height,
						stride: surface.cached_width * 4,
						format,
					};

					let mut memfd = match nix::sys::memfd::memfd_create(
						c"compositor-wayland",
						nix::sys::memfd::MemFdCreateFlag::empty(),
					) {
						Ok(memfd) => BufWriter::new(File::from(memfd)),
						Err(e) => {
							eprintln!("Wayland: failed to allocate memfd to send window data: {}", e);
							continue;
						}
					};

					for pixel in surface.cached_pixels.iter() {
						if let Err(e) = pixel.write_to_with_endian(&mut memfd, Endian::Little) {
							eprintln!("Wayland: failed to write to memfd to send window data: {}", e);
							continue 'outer;
						}
					}

					let memfd = match memfd.into_inner() {
						Ok(memfd) => memfd,
						Err(e) => {
							eprintln!("Wayland: failed to write to memfd to send window data: {}", e);
							continue;
						}
					};

					let contents = WithFd {
						cmd: contents,
						fd: memfd.into(),
					};

					if let Err(e) = contents.write_as_packet(shell_id, &connection) {
						eprintln!("Wayland: failed to send window contents to the shell: {}", e);
					}
				}

				if let Err(e) = WindowContentDoneEvent.write_as_packet(shell_id, &connection) {
					eprintln!("Wayland: failed to send window contents to the shell: {}", e);
				}
			}
			Ok(None) => {}
			Err(types::WaylandError::IOError(e)) => eprintln!("Wayland IO error: {}", e),
			Err(types::WaylandError::NixError(e)) => eprintln!("Wayland Nix error: {}", e),
			Err(types::WaylandError::UnrecognisedObject) => eprintln!("Wayland: unrecognised object"),
			Err(types::WaylandError::ProtocolError {
				object_id,
				code,
				message,
			}) => disconnect_with_error(event.client_id, client, object_id, code, message),
		}
	}
}

fn send_shortcut_event(client: &Client, shortcut_id: u32, event: &impl WaylandPayload) {
	if let Err(e) = event.write_as_packet(shortcut_id, &client.connection) {
		eprintln!("Wayland: failed to write Global Shortcut event: {}", e);
	}
}

/// Sends a client a protocol error (a wl_display.error) and hangs up on it, for when it breaks the protocol.
fn disconnect_with_error(client_id: u32, client: &Client, object_id: u32, code: u32, message: String) {
	eprintln!("Wayland: client {} broke the protocol: {}", client_id, message);

	// Tell the client why, then hang up on it. Shutting the socket down makes the event loop see the disconnect,
	// which cleans the client up the same way as if it had left on its own.
	let error = ErrorEvent {
		object_id,
		code,
		message: WaylandEncodedString(message),
	};
	if let Err(e) = error.write_as_packet(WL_DISPLAY_OBJECT_ID, &client.connection) {
		eprintln!("Wayland: failed to send error to client {}: {}", client_id, e);
	}
	client.connection.shutdown(std::net::Shutdown::Both).ok();
}

// A request from a client as to what layer to put a surface on, or to update its layer/surface properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum LayerRequest {
	Bottom = 0,
	Background = 1,
	Unset = 2,
	Top = 3,
	Overlay = 4,
}

pub enum CompositorClientEvent {
	NewWindow(u32, i32, i32, LayerRequest), // surface_id, x, y, layer
	CloseWindow(u32),                       // surface_id
	NewShellRegister(u32),                  // the shell's object id
	GetWindowMetaData(u32),                 // the shell's object id, to send the replies to
	GetWindowContents(u32),                 // the shell's object id, to send the replies to
}

/// wl_shm's format code for 32-bit pixels with alpha, the format most clients use.
const SHM_FORMAT_ARGB8888: u32 = 0;

/// Hands out window ids for the desktop shell.
struct WindowIds(u32);
impl WindowIds {
	pub fn next(&mut self) -> u32 {
		let id = self.0;
		self.0 += 1;
		id
	}
}
