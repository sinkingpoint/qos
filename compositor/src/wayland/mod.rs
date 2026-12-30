mod display;
#[macro_use]
mod macros;
mod buffer;
mod compositor;
mod keyboard;
mod layout;
mod output;
mod pointer;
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

use std::{cell::RefCell, collections::HashMap, mem::take, rc::Rc};

pub use output::DisplayGeometry;
pub use types::WaylandPacket;
use wayland::{
	display::{ErrorEvent, WL_DISPLAY_OBJECT_ID},
	types::{WaylandEncodedString, WaylandPayload},
};

use crate::{
	VideoBuffer,
	cursor::CursorEvent,
	events::wayland::WaylandEvent,
	keyboard::KeyEvent,
	wayland::{
		layout::Rectangle,
		pointer::{ButtonCode, ButtonEvent, ButtonState},
		types::{Client, SubsystemType},
	},
};

struct SceneEntry {
	client_id: u32,
	surface_id: u32,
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
	scene: Vec<SceneEntry>,
	global_damage: Vec<Rectangle>,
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

	pub fn handle_key_event(&mut self, event: KeyEvent) {
		self.keyboard.handle_input(event);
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
			Ok(Some(CompositorClientEvent::NewWindow(_toplevel_id, surface_id, x, y, layer))) => {
				let z_index = self.scene.iter().filter(|entry| entry.layer <= layer).count();
				self.scene.insert(
					z_index,
					SceneEntry {
						client_id: event.client_id,
						surface_id,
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
			Ok(None) => {}
			Err(types::WaylandError::IOError(e)) => eprintln!("Wayland IO error: {}", e),
			Err(types::WaylandError::NixError(e)) => eprintln!("Wayland Nix error: {}", e),
			Err(types::WaylandError::UnrecognisedObject) => eprintln!("Wayland: unrecognised object"),
			Err(types::WaylandError::ProtocolError {
				object_id,
				code,
				message,
			}) => {
				eprintln!("Wayland: client {} broke the protocol: {}", event.client_id, message);

				// Tell the client why, then hang up on it. Shutting the socket down makes the event loop see the
				// disconnect, which cleans the client up the same way as if it had left on its own.
				let error = ErrorEvent {
					object_id,
					code,
					message: WaylandEncodedString(message),
				};
				if let Err(e) = error.write_as_packet(WL_DISPLAY_OBJECT_ID, &client.connection) {
					eprintln!("Wayland: failed to send error to client {}: {}", event.client_id, e);
				}
				client.connection.shutdown(std::net::Shutdown::Both).ok();
			}
		}
	}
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
	NewWindow(Option<u32>, u32, i32, i32, LayerRequest), // toplevel_id, surface_id, x, y, layer
	CloseWindow(u32),                                    // surface_id
}
