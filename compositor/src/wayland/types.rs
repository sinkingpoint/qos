use std::{
	cell::RefCell,
	collections::{HashMap, VecDeque},
	os::{fd::OwnedFd, unix::net::UnixStream},
	rc::Rc,
	sync::Arc,
};

use bytestruct::{Endian, ReadFromWithEndian};
use thiserror::Error;

pub use wayland::types::{WaylandEncodedString, WaylandPacket};

use crate::{
	VideoBuffer,
	keyboard::{KeyEvent, Modifiers},
	wayland::{
		CompositorClientEvent, LayerRequest,
		buffer::Buffer,
		compositor::Compositor,
		display::Display,
		keyboard::{KeyEnterCommand, KeyEventPacket, KeyLeaveCommand, Keyboard, ModifiersCommand},
		layout::{Layout, Rectangle, WindowStyle},
		output::{DisplayGeometry, Output},
		pointer::{ButtonEvent, Pointer},
		qos_desktop_shell_v1::{QosDesktopShellV1, QosDesktopShellV1Shortcut},
		qos_window_style_v1::{QosWindowStyleV1Shell, QosWindowStyleV1WindowShape},
		registry::Registry,
		seat::Seat,
		shm::{SharedMemory, SharedMemoryPool},
		surface::Surface,
		xdg_surface::XDGSurface,
		xdg_toplevel::XdgTopLevel,
		xdg_wm_base::XdgWmBase,
		zwlr_layer_shell_v1::{ZwlrLayerShellV1, ZwlrLayerSurfaceV1},
	},
};
use wayland::{
	buffer::ReleaseEvent,
	surface::CommitRequest,
	xdg_surface::ERROR_UNCONFIGURED_BUFFER,
	zwlr_layer_shell_v1::{Anchor, Layer},
};
use wayland::{
	pointer::{EnterEvent, FrameEvent, LeaveEvent, MoveEvent},
	types::WaylandPayload,
};

pub trait SubSystem {
	type Request: CommandRegistry;
	const NAME: &'static str;
	const VERSION: u32 = 1;
	fn parse_command(&self, command: WaylandPacket, fds: &mut VecDeque<OwnedFd>) -> Option<Self::Request> {
		Self::Request::parse(command, fds)
	}
}

#[derive(Debug, Error)]
pub enum WaylandError {
	#[error("IO error: {0}")]
	IOError(#[from] std::io::Error),
	#[error("Nix error: {0}")]
	NixError(#[from] nix::Error),
	#[error("Unrecognised object")]
	UnrecognisedObject,
	/// The client broke the protocol. It gets sent a wl_display.error, and is disconnected.
	#[error("Protocol error on object {object_id} (code {code}): {message}")]
	ProtocolError { object_id: u32, code: u32, message: String },
}

pub type WaylandResult<T> = Result<T, WaylandError>;

pub enum ClientEffect {
	Register(u32, SubsystemType),
	Unregister(u32),
	StartDrag,
	DestroySelf,
	NewExclusiveZone(Anchor, i32),
	/// The desktop shell wants every window's details. Only the compositor as a whole can see them all.
	GetWindowMetaData,
	/// The desktop shell wants every window's contents.
	GetWindowContents,
}

pub trait Command<T: SubSystem>
where
	Self: Sized,
{
	fn handle(self, connection: &Arc<UnixStream>, subsystem: &mut T) -> WaylandResult<Option<ClientEffect>>;
}

pub trait CommandRegistry {
	fn parse(command: WaylandPacket, fds: &mut VecDeque<OwnedFd>) -> Option<Self>
	where
		Self: std::marker::Sized;
}

pub trait FromPacket: Sized {
	fn from_packet(packet: WaylandPacket, fds: &mut VecDeque<OwnedFd>) -> Option<Self>;
}

impl<T: ReadFromWithEndian> FromPacket for T {
	fn from_packet(packet: WaylandPacket, _fds: &mut VecDeque<OwnedFd>) -> Option<Self> {
		T::read_from_with_endian(&mut std::io::Cursor::new(packet.payload), Endian::Little).ok()
	}
}

pub struct WithFd<T> {
	pub cmd: T,
	pub fd: OwnedFd,
}

impl<T: ReadFromWithEndian> FromPacket for WithFd<T> {
	fn from_packet(packet: WaylandPacket, fds: &mut VecDeque<OwnedFd>) -> Option<Self> {
		let cmd = T::read_from_with_endian(&mut std::io::Cursor::new(packet.payload), Endian::Little).ok()?;
		let fd = fds.pop_front()?;
		Some(Self { cmd, fd })
	}
}

pub struct DragState {
	top_level_id: u32,
	initial_pointer: Option<(i32, i32)>,
}

pub struct Client {
	pub connection: Arc<UnixStream>,
	pub objects: HashMap<u32, SubsystemType>,
	fds: VecDeque<OwnedFd>,
	pub dragging: Option<DragState>,
	pub display_geometry: DisplayGeometry,
	pub layout_manager: Rc<RefCell<Box<dyn Layout>>>,
}

impl Client {
	pub fn new(
		connection: Arc<UnixStream>,
		display_geometry: DisplayGeometry,
		layout_manager: Rc<RefCell<Box<dyn Layout>>>,
	) -> Self {
		let mut objects = HashMap::new();
		objects.insert(1, SubsystemType::Display(Display::new(display_geometry.clone())));
		Self {
			connection,
			objects,
			fds: VecDeque::new(),
			dragging: None,
			display_geometry,
			layout_manager,
		}
	}

	// Copies a newly committed buffer into the surface's cached pixels and releases it back to the
	// client. Does nothing if the current commit has already been consumed.
	pub fn update_surface_cache(&mut self, surface_id: u32) {
		let mut cache_update: Option<(Vec<u32>, i32, i32)> = None;
		let mut release_buffer_id: Option<u32> = None;
		if let Some(SubsystemType::Surface(surface)) = self.objects.get(&surface_id)
			&& surface.committed
			&& !surface.blitted
			&& let Some((buffer_id, _, _)) = surface.attached_buffer
		{
			let buffer = match self.objects.get(&buffer_id) {
				Some(SubsystemType::Buffer(buffer)) => buffer,
				_ => return,
			};

			let mem_pool = match self.objects.get(&buffer.pool_id) {
				Some(SubsystemType::SharedMemoryPool(pool)) => pool,
				_ => return,
			};

			release_buffer_id = Some(buffer_id);

			if buffer.offset >= 0 {
				let stride_pixels = (buffer.stride / 4) as usize;
				let width = buffer.width as usize;
				let height = buffer.height as usize;
				let mut pixels = vec![0u32; width * height];
				let src_base = unsafe { (mem_pool.ptr.add(buffer.offset as usize)) as *const u32 };
				for row in 0..height {
					unsafe {
						std::ptr::copy_nonoverlapping(
							src_base.add(row * stride_pixels),
							pixels.as_mut_ptr().add(row * width),
							width,
						);
					}
				}
				cache_update = Some((pixels, buffer.width, buffer.height));
			}
		}

		let Some(buffer_id) = release_buffer_id else {
			return;
		};

		if let Some(SubsystemType::Surface(surface)) = self.objects.get_mut(&surface_id) {
			// The commit has been consumed: later blits draw from the cache.
			surface.blitted = true;
			if let Some((pixels, width, height)) = cache_update {
				surface.cached_pixels = pixels;
				if width != surface.cached_width || height != surface.cached_height {
					let w = width.max(surface.cached_width);
					let h = height.max(surface.cached_height);
					surface.attached_damage.push(Rectangle::new(0, 0, w, h));
				}
				surface.cached_width = width;
				surface.cached_height = height;
			}
		}

		if let Err(e) = ReleaseEvent.write_as_packet(buffer_id, &self.connection) {
			eprintln!("Failed to send wl_buffer.release packet: {}", e);
		}
	}

	pub fn blit_surface(
		&mut self,
		surface_id: u32,
		x: i32,
		y: i32,
		clip: Option<Rectangle>,
		framebuffer: &mut VideoBuffer,
	) {
		let window_style = self.window_style_for_surface(surface_id).unwrap_or_default();
		let mut blitted_rects: Option<(u32, i32, i32, i32, i32)> = None; // (surface_id, x, y, width, height)
		if let Some(SubsystemType::Surface(surface)) = self.objects.get(&surface_id)
			&& surface.committed
			&& surface.attached_buffer.is_some()
		{
			if surface.cached_width <= 0 || surface.cached_height <= 0 || surface.cached_pixels.is_empty() {
				return;
			}

			let Some(mut surface_clip) = Rectangle::new(x, y, surface.cached_width, surface.cached_height).intersect(
				&Rectangle::new(0, 0, framebuffer.width as i32, framebuffer.height as i32),
			) else {
				// The window is off the screen entirely.
				return;
			};

			if let Some(clip) = clip {
				surface_clip = if let Some(c) = surface_clip.intersect(&clip) {
					c
				} else {
					return;
				}
			}

			let width = surface.cached_width;
			let height = surface.cached_height;
			let src_stride = width as usize;
			let pixels = surface.cached_pixels.as_ptr();

			// Copies the part of `rect` (in screen coordinates) that falls inside `surface_clip`.
			let mut blit = |rect: Rectangle| {
				let Some(r) = rect.intersect(&surface_clip) else {
					return;
				};
				let src = unsafe { pixels.add((r.y - y) as usize * src_stride).add((r.x - x) as usize) };
				framebuffer.blit_and_mark_dirty(
					src,
					src_stride as u32,
					r.x as u32,
					r.y as u32,
					r.width as u32,
					r.height as u32,
				);
			};

			let radius = (window_style.corner_radius as i32).min(width.min(height) / 2);

			// Everything between the top and bottom corner rows is full width, so copy it in one go.
			blit(Rectangle::new(x, y + radius, width, height - 2 * radius));

			// Each corner row is shortened at both ends by how far the curve is from the edge.
			for row in (0..radius).chain(height - radius..height) {
				let screen_y = y + row;
				if screen_y < surface_clip.y || screen_y >= surface_clip.y + surface_clip.height {
					continue;
				}

				let inset = corner_inset(row, height, radius);
				blit(Rectangle::new(x + inset, screen_y, width - 2 * inset, 1));
			}
			blitted_rects = Some((surface_id, x, y, surface.cached_width, surface.cached_height));
		}

		if let Some((surface_id, x, y, width, height)) = blitted_rects
			&& let Some(SubsystemType::Surface(surface)) = self.objects.get_mut(&surface_id)
		{
			surface.last_blit_rect = Some((x, y, width, height));
		}
	}

	pub fn send_frame_callbacks(&mut self, surface_id: u32) {
		if let Some(SubsystemType::Surface(surface)) = self.objects.get_mut(&surface_id) {
			surface.mark_blitted(&self.connection);
		}
	}

	pub fn handle_drag(&mut self, x: i32, y: i32) -> WaylandResult<()> {
		if let Some(drag_state) = &mut self.dragging {
			if drag_state.initial_pointer.is_none() {
				drag_state.initial_pointer = Some((x, y));
			} else {
				let (initial_x, initial_y) = drag_state.initial_pointer.unwrap();
				let delta_x = x - initial_x;
				let delta_y = y - initial_y;

				if let Some(SubsystemType::XdgTopLevel(top_level)) = self.objects.get_mut(&drag_state.top_level_id) {
					top_level.x += delta_x;
					top_level.y += delta_y;
				}
				drag_state.initial_pointer = Some((x, y));
			}
		}

		Ok(())
	}

	pub fn end_drag(&mut self) {
		self.dragging = None;
	}

	pub fn dragging_surface_id(&self) -> Option<u32> {
		let top_level_id = self.dragging.as_ref()?.top_level_id;
		self.derive_surface_id_from_top_level_id(top_level_id)
	}

	pub fn surface_origin(&self, surface_id: u32) -> Option<(i32, i32)> {
		for obj in self.objects.values() {
			if let SubsystemType::XdgSurface(xdg_surface) = obj
				&& xdg_surface.surface_id == surface_id
			{
				for top_obj in self.objects.values() {
					if let SubsystemType::XdgTopLevel(top_level) = top_obj
						&& top_level.xdg_surface == xdg_surface.id
					{
						return Some((top_level.x, top_level.y));
					}
				}
			}
		}

		None
	}

	// Returns the size in (w, h) of the last blitted thing of the given surface id.
	pub fn surface_size(&self, surface_id: u32) -> Option<(i32, i32)> {
		if let Some(SubsystemType::Surface(s)) = self.objects.get(&surface_id) {
			return Some((s.cached_width, s.cached_height));
		}

		None
	}

	pub fn handle_focus_enter(
		&mut self,
		serial: u32,
		top_level_id: u32,
		keyboard: &crate::keyboard::Keyboard,
	) -> WaylandResult<()> {
		let keyboard_id = self
			.objects
			.iter()
			.find_map(|(id, s)| matches!(s, SubsystemType::Keyboard(_)).then_some(*id))
			.ok_or(WaylandError::UnrecognisedObject)?;

		let surface_id = self
			.derive_surface_id_from_top_level_id(top_level_id)
			.ok_or(WaylandError::UnrecognisedObject)?;

		let enter_event = KeyEnterCommand {
			serial,
			surface_id,
			keys: bytestruct::LengthPrefixedVec::new(vec![]),
		};
		enter_event.write_as_packet(keyboard_id, &self.connection)?;

		let modifiers_event = ModifiersCommand {
			serial,
			depressed: keyboard.depressed.bits(),
			latched: Modifiers::empty().bits(),
			locked: keyboard.locked.bits(),
			group: 0,
		};
		Ok(modifiers_event.write_as_packet(keyboard_id, &self.connection)?)
	}

	pub fn handle_focus_leave(&mut self, serial: u32, top_level_id: u32) -> WaylandResult<()> {
		let keyboard_id = self
			.objects
			.iter()
			.find_map(|(id, s)| matches!(s, SubsystemType::Keyboard(_)).then_some(*id))
			.ok_or(WaylandError::UnrecognisedObject)?;

		let surface_id = self
			.derive_surface_id_from_top_level_id(top_level_id)
			.ok_or(WaylandError::UnrecognisedObject)?;

		let leave_event = KeyLeaveCommand { serial, surface_id };
		Ok(leave_event.write_as_packet(keyboard_id, &self.connection)?)
	}

	pub fn handle_key_event(
		&mut self,
		serial: u32,
		key_event: KeyEvent,
		keyboard: &crate::keyboard::Keyboard,
	) -> WaylandResult<()> {
		let keyboard_id = self
			.objects
			.iter()
			.find_map(|(id, s)| matches!(s, SubsystemType::Keyboard(_)).then_some(*id))
			.ok_or(WaylandError::UnrecognisedObject)?;

		let (code, state) = match key_event {
			KeyEvent::KeyPress(code) => (code, 1),
			KeyEvent::KeyRelease(code) => (code, 0),
			// Clients repeat keys themselves, from repeat_info, so the kernel's repeats would double them up.
			KeyEvent::KeyRepeat(_) => return Ok(()),
		};

		let raw_key_code: u16 = code.into();
		let time = nix::time::clock_gettime(nix::time::ClockId::CLOCK_MONOTONIC)?;
		let time_ms = time.tv_sec() as u64 * 1000 + time.tv_nsec() as u64 / 1_000_000;
		let event = KeyEventPacket {
			serial,
			time: time_ms as u32,
			key: raw_key_code as u32,
			state,
		};
		event.write_as_packet(keyboard_id, &self.connection)?;

		if code.is_modifier() {
			let modifiers_event = ModifiersCommand {
				serial,
				depressed: keyboard.depressed.bits(),
				latched: Modifiers::empty().bits(),
				locked: keyboard.locked.bits(),
				group: 0,
			};
			modifiers_event.write_as_packet(keyboard_id, &self.connection)?;
		}

		Ok(())
	}

	// Returns the ID of the surface at the given coordinates, if any.
	pub fn surface_at(&self, x: i32, y: i32) -> Option<u32> {
		for (obj_id, obj) in self.objects.iter() {
			if let SubsystemType::XdgTopLevel(xdg_toplevel) = obj
				&& let Some(SubsystemType::XdgSurface(xdg_surface)) = self.objects.get(&xdg_toplevel.xdg_surface)
				&& let Some(SubsystemType::Surface(surface)) = self.objects.get(&xdg_surface.surface_id)
				&& let Some((buffer_id, subsurface_x, subsurface_y)) = surface.attached_buffer
				&& let Some(SubsystemType::Buffer(buffer)) = self.objects.get(&buffer_id)
			{
				let surface_x = subsurface_x + xdg_toplevel.x;
				let surface_y = subsurface_y + xdg_toplevel.y;
				if x >= surface_x && x < surface_x + buffer.width && y >= surface_y && y < surface_y + buffer.height {
					return Some(*obj_id);
				}
			}
		}
		None
	}

	// send_enter_event needs to be its own thing, because it needs to transform the global
	// coordinates of the pointer into surface-local coordinates, which requires looking up the
	// position of the surface and the position of the buffer attached to the surface.
	pub fn send_enter_event(&self, serial: u32, top_level_id: u32, x: i32, y: i32) -> WaylandResult<()> {
		let (pointer_id, pointer_version) = self
			.objects
			.iter()
			.find_map(|(id, s)| {
				if let SubsystemType::Pointer(s) = s {
					Some((*id, s.version))
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;

		let top_level = self
			.objects
			.get(&top_level_id)
			.and_then(|s| {
				if let SubsystemType::XdgTopLevel(xdg_toplevel) = s {
					Some(xdg_toplevel)
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;

		// Make the enter_event relative to the surface's position
		let surface_id = self
			.derive_surface_id_from_top_level_id(top_level_id)
			.ok_or(WaylandError::UnrecognisedObject)?;

		let surface = self
			.objects
			.get(&surface_id)
			.and_then(|s| {
				if let SubsystemType::Surface(surface) = s {
					Some(surface)
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;

		let surface_x = surface
			.attached_buffer
			.map(|(_, subsurface_x, _)| subsurface_x)
			.unwrap_or(0)
			+ top_level.x;
		let surface_y = surface
			.attached_buffer
			.map(|(_, _, subsurface_y)| subsurface_y)
			.unwrap_or(0)
			+ top_level.y;
		let relative_x = x - surface_x;
		let relative_y = y - surface_y;

		let enter_event = EnterEvent {
			serial,
			surface_id,
			x: relative_x * 256,
			y: relative_y * 256,
		};
		enter_event.write_as_packet(pointer_id, &self.connection)?;

		if pointer_version >= 5 {
			FrameEvent.write_as_packet(pointer_id, &self.connection)?;
		}

		Ok(())
	}

	pub fn send_leave_event(&self, serial: u32, top_level_id: u32) -> WaylandResult<()> {
		let (pointer_id, pointer_version) = self
			.objects
			.iter()
			.find_map(|(id, s)| {
				if let SubsystemType::Pointer(s) = s {
					Some((*id, s.version))
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;

		let surface_id = self
			.derive_surface_id_from_top_level_id(top_level_id)
			.ok_or(WaylandError::UnrecognisedObject)?;
		let leave_event = LeaveEvent { serial, surface_id };
		leave_event.write_as_packet(pointer_id, &self.connection)?;
		if pointer_version >= 5 {
			FrameEvent.write_as_packet(pointer_id, &self.connection)?;
		}

		Ok(())
	}

	pub fn send_move_event(&self, top_level_id: u32, x: i32, y: i32) -> WaylandResult<()> {
		let (pointer_id, pointer_version) = self
			.objects
			.iter()
			.find_map(|(id, s)| {
				if let SubsystemType::Pointer(s) = s {
					Some((*id, s.version))
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;
		let top_level = self
			.objects
			.get(&top_level_id)
			.and_then(|s| {
				if let SubsystemType::XdgTopLevel(xdg_toplevel) = s {
					Some(xdg_toplevel)
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;

		// Make the move_event relative to the surface's position
		let surface_id = self
			.derive_surface_id_from_top_level_id(top_level_id)
			.ok_or(WaylandError::UnrecognisedObject)?;

		let surface = self
			.objects
			.get(&surface_id)
			.and_then(|s| {
				if let SubsystemType::Surface(surface) = s {
					Some(surface)
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;

		let surface_x = surface
			.attached_buffer
			.map(|(_, subsurface_x, _)| subsurface_x)
			.unwrap_or(0)
			+ top_level.x;
		let surface_y = surface
			.attached_buffer
			.map(|(_, _, subsurface_y)| subsurface_y)
			.unwrap_or(0)
			+ top_level.y;
		let relative_x = x - surface_x;
		let relative_y = y - surface_y;

		let time = nix::time::clock_gettime(nix::time::ClockId::CLOCK_MONOTONIC)?;
		let ms = time.tv_sec() * 1000 + time.tv_nsec() / 1_000_000;
		MoveEvent {
			time: ms as u32,
			x: relative_x * 256,
			y: relative_y * 256,
		}
		.write_as_packet(pointer_id, &self.connection)?;
		if pointer_version >= 5 {
			FrameEvent.write_as_packet(pointer_id, &self.connection)?;
		}
		Ok(())
	}

	pub fn send_button_event(&self, event: ButtonEvent) -> WaylandResult<()> {
		let (pointer_id, pointer_version) = self
			.objects
			.iter()
			.find_map(|(id, s)| {
				if let SubsystemType::Pointer(s) = s {
					Some((*id, s.version))
				} else {
					None
				}
			})
			.ok_or(WaylandError::UnrecognisedObject)?;

		event.write_as_packet(pointer_id, &self.connection)?;
		if pointer_version >= 5 {
			FrameEvent.write_as_packet(pointer_id, &self.connection)?;
		}
		Ok(())
	}

	// Returns the surface ID associated with the given top level ID, if it exists.
	pub fn derive_surface_id_from_top_level_id(&self, top_level_id: u32) -> Option<u32> {
		if let Some(SubsystemType::XdgTopLevel(top_level)) = self.objects.get(&top_level_id)
			&& let Some(SubsystemType::XdgSurface(xdg_surface)) = self.objects.get(&top_level.xdg_surface)
			&& let Some(SubsystemType::Surface(_)) = self.objects.get(&xdg_surface.surface_id)
		{
			return Some(xdg_surface.surface_id);
		}

		if let Some(SubsystemType::ZwlrLayerSurfaceV1(layer_surface)) = self.objects.get(&top_level_id)
			&& let Some(SubsystemType::Surface(_)) = self.objects.get(&layer_surface.surface_id)
		{
			return Some(layer_surface.surface_id);
		}
		None
	}

	fn reflow(&mut self, moves: Vec<(u32, Rectangle)>) {
		for (id, geometry) in moves {
			if let Some(SubsystemType::XdgTopLevel(top_level)) = self.objects.get_mut(&id) {
				top_level.x = geometry.x;
				top_level.y = geometry.y;

				// TODO: Notify the client so we can resize here as well. The current FloatingLayout
				// never resizes windows, but when we add tiling layouts we'll need to do this.
			}
		}
	}

	pub fn top_level_for_surface(&self, surface_id: u32) -> Option<&XdgTopLevel> {
		// The toplevel points at its xdg_surface, not the wl_surface, so go through the surface's role.
		let SubsystemType::Surface(surface) = self.objects.get(&surface_id)? else {
			return None;
		};
		let xdg_surface_id = surface.role_id?;

		self.objects.values().find_map(|s| match s {
			SubsystemType::XdgTopLevel(tl) if tl.xdg_surface == xdg_surface_id => Some(tl),
			_ => None,
		})
	}

	pub fn window_style_for_surface(&self, surface_id: u32) -> Option<WindowStyle> {
		let window_shape_id = self.top_level_for_surface(surface_id)?.window_shape_id?;
		if let SubsystemType::QosWindowStyleV1WindowShape(shape) = self.objects.get(&window_shape_id)? {
			return Some(WindowStyle {
				corner_radius: shape.corner_radius,
			});
		}

		None
	}

	pub fn handle_event(
		&mut self,
		command: WaylandPacket,
		fds: Vec<OwnedFd>,
	) -> WaylandResult<Option<CompositorClientEvent>> {
		self.fds.extend(fds);
		let object_id = command.object_id;
		let is_surface_commit = matches!(self.objects.get(&object_id), Some(SubsystemType::Surface(_)))
			&& command.opcode == CommitRequest::OPCODE;
		let Some(subsystem) = self.objects.get_mut(&object_id) else {
			return Err(WaylandError::UnrecognisedObject);
		};
		match subsystem.handle_command(&self.connection, command, &mut self.fds)? {
			Some(ClientEffect::Register(id, obj)) => {
				let mut compositor_event: Option<CompositorClientEvent> = None;
				if let SubsystemType::ZwlrLayerSurfaceV1(layer_surface) = &obj {
					let surface_id = layer_surface.surface_id;
					if let Some(SubsystemType::Surface(surface)) = self.objects.get_mut(&surface_id) {
						surface.role_id = Some(id);
					}
				} else if let SubsystemType::QosWindowStyleV1WindowShape(window_shape) = &obj {
					if let Some(SubsystemType::XdgTopLevel(top_level)) = self.objects.get_mut(&window_shape.toplevel_id)
					{
						top_level.window_shape_id = Some(id);
					}
				} else if let SubsystemType::XdgSurface(xdg_surface) = &obj {
					if let Some(SubsystemType::Surface(surface)) = self.objects.get_mut(&xdg_surface.surface_id) {
						surface.role_id = Some(id);
					}
				} else if let SubsystemType::QosDesktopShellV1(_) = &obj {
					compositor_event = Some(CompositorClientEvent::NewShellRegister(id));
				}
				self.objects.insert(id, obj);
				if compositor_event.is_some() {
					return Ok(compositor_event);
				}
			}
			Some(ClientEffect::Unregister(id)) => {
				self.objects.remove(&id);
			}
			Some(ClientEffect::DestroySelf) => {
				if let SubsystemType::XdgTopLevel(_) = subsystem {
					let reflows = self.layout_manager.borrow_mut().remove_window(object_id);
					self.reflow(reflows);
					if let Some(surface_id) = self.derive_surface_id_from_top_level_id(object_id) {
						return Ok(Some(CompositorClientEvent::CloseWindow(surface_id)));
					}
				} else if let SubsystemType::ZwlrLayerSurfaceV1(_) = subsystem {
					let reflows = self.layout_manager.borrow_mut().remove_exclusive_zone(object_id);
					self.reflow(reflows);
					if let Some(surface_id) = self.derive_surface_id_from_top_level_id(object_id) {
						return Ok(Some(CompositorClientEvent::CloseWindow(surface_id)));
					}
				}
				self.objects.remove(&object_id);
			}
			Some(ClientEffect::StartDrag) => {
				self.dragging = Some(DragState {
					top_level_id: object_id,
					initial_pointer: None,
				});
			}
			Some(ClientEffect::NewExclusiveZone(anchor, size)) => {
				let reflows = self
					.layout_manager
					.borrow_mut()
					.new_exclusive_zone(object_id, anchor, size);
				self.reflow(reflows);
			}
			// The replies go to the shell object the request came in on.
			Some(ClientEffect::GetWindowMetaData) => {
				return Ok(Some(CompositorClientEvent::GetWindowMetaData(object_id)));
			}
			Some(ClientEffect::GetWindowContents) => {
				return Ok(Some(CompositorClientEvent::GetWindowContents(object_id)));
			}
			None => {}
		}

		if is_surface_commit {
			let role_info = if let Some(SubsystemType::Surface(surface)) = self.objects.get(&object_id) {
				surface
					.role_id
					.map(|role_id| (role_id, surface.attached_buffer.is_some()))
			} else {
				None
			};
			if let Some((role_id, has_buffer)) = role_info
				&& let Some(SubsystemType::ZwlrLayerSurfaceV1(layer_surface)) = self.objects.get_mut(&role_id)
			{
				let was_mapped = layer_surface.mapped;
				layer_surface.on_surface_committed(&self.connection, has_buffer, &self.display_geometry)?;

				if !was_mapped && layer_surface.mapped {
					let (x, y) = layer_surface.compute_position(&self.display_geometry);
					return Ok(Some(CompositorClientEvent::NewWindow(
						object_id,
						x,
						y,
						match layer_surface.layer {
							Layer::Background => LayerRequest::Background,
							Layer::Bottom => LayerRequest::Bottom,
							Layer::Top => LayerRequest::Top,
							Layer::Overlay => LayerRequest::Overlay,
						},
					)));
				}

				if was_mapped && !layer_surface.mapped {
					return Ok(Some(CompositorClientEvent::CloseWindow(object_id)));
				}
			} else if let Some((role_id, has_buffer)) = role_info {
				let top_level_id = self.objects.iter().find_map(|(id, obj)| {
					if let SubsystemType::XdgTopLevel(top_level) = obj
						&& top_level.xdg_surface == role_id
					{
						Some(*id)
					} else {
						None
					}
				});

				let xdg_state = if let Some(SubsystemType::XdgSurface(xdg_surface)) = self.objects.get_mut(&role_id) {
					// Windows are only mapped here, on commit, once they've been configured. A buffer before then is the
					// client breaking xdg-shell.
					if has_buffer && !xdg_surface.configured {
						return Err(WaylandError::ProtocolError {
							object_id: role_id,
							code: ERROR_UNCONFIGURED_BUFFER,
							message: "a buffer was committed before the first configure was acked".to_string(),
						});
					}

					let now_mapped = xdg_surface.configured && has_buffer && top_level_id.is_some();
					let was_mapped = xdg_surface.mapped;
					xdg_surface.mapped = now_mapped;
					Some((was_mapped, now_mapped))
				} else {
					None
				};

				let Some((was_mapped, now_mapped)) = xdg_state else {
					return Ok(None);
				};

				if !was_mapped
					&& now_mapped && let Some(top_level_id) = top_level_id
					&& let Some(SubsystemType::Surface(surface)) = self.objects.get(&object_id)
					&& let Some((buffer_id, _, _)) = surface.attached_buffer
					&& let Some(SubsystemType::Buffer(buffer)) = self.objects.get(&buffer_id)
				{
					let reflows = self.layout_manager.borrow_mut().new_window(
						top_level_id,
						Rectangle {
							x: 0,
							y: 0,
							width: buffer.width,
							height: buffer.height,
						},
					);
					self.reflow(reflows);

					if let Some(SubsystemType::XdgTopLevel(top_level)) = self.objects.get(&top_level_id) {
						return Ok(Some(CompositorClientEvent::NewWindow(
							object_id,
							top_level.x,
							top_level.y,
							LayerRequest::Unset,
						)));
					}
				}

				if was_mapped
					&& !now_mapped && let Some(top_level_id) = top_level_id
				{
					let reflows = self.layout_manager.borrow_mut().remove_window(top_level_id);
					self.reflow(reflows);
					return Ok(Some(CompositorClientEvent::CloseWindow(object_id)));
				}
			}
		}
		Ok(None)
	}
}

// How many pixels to skip at each end of `row` (counted from the window's top) so the corners
// are rounded with `radius`. Rows outside the top and bottom `radius` rows have no inset.
fn corner_inset(row: i32, height: i32, radius: i32) -> i32 {
	let dy = if row < radius {
		radius - row
	} else if row >= height - radius {
		row - (height - 1 - radius)
	} else {
		return 0;
	};

	// Same curve as qui's fill_rounded_rectangle: the furthest x inside the circle for this row.
	let limit = (radius * radius + radius - 1 - dy * dy).max(0);
	let dx = (limit as f64).sqrt() as i32;
	radius - dx
}

subsystem_type! {
	Display(Display),
	Registry(Registry),
	Compositor(Compositor),
	Surface(Surface),
	SharedMemory(SharedMemory),
	SharedMemoryPool(SharedMemoryPool),
	Buffer(Buffer),
	XdgWmBase(XdgWmBase),
	XdgSurface(XDGSurface),
	XdgTopLevel(XdgTopLevel),
	Seat(Seat),
	Pointer(Pointer),
	Keyboard(Keyboard),
	Output(Output),
	ZwlrLayerShellV1(ZwlrLayerShellV1),
	ZwlrLayerSurfaceV1(ZwlrLayerSurfaceV1),
	QosWindowStyleV1Shell(QosWindowStyleV1Shell),
	QosWindowStyleV1WindowShape(QosWindowStyleV1WindowShape),
	QosDesktopShellV1(QosDesktopShellV1),
	QosDesktopShellV1Shortcut(QosDesktopShellV1Shortcut),
}
