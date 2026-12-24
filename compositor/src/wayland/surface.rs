use std::{os::unix::net::UnixStream, sync::Arc};

use nix::time::{ClockId, clock_gettime};
use wayland::surface::{AttachRequest, CommitRequest, DestroyRequest, FrameRequest};
use wayland::surface::{DamageRequest, FrameCallbackEvent};
use wayland::types::WaylandPayload;

use crate::wayland::layout::Rectangle;
use crate::wayland::types::{ClientEffect, Command, SubSystem, WaylandResult};

pub struct Surface {
	pub attached_buffer: Option<(u32, i32, i32)>,
	pub attached_damage: Vec<Rectangle>,
	pub pending_attached_buffer: Option<Option<(u32, i32, i32)>>,
	pub pending_damage: Vec<Rectangle>,
	pub last_blit_rect: Option<(i32, i32, i32, i32)>,
	pub committed: bool,
	pub blitted: bool,
	pub cached_pixels: Vec<u32>,
	pub cached_width: i32,
	pub cached_height: i32,
	pub pending_callbacks: Vec<u32>,
	pub role_id: Option<u32>, // ID of the role object (e.g., xdg_surface) associated with this surface
}

impl Surface {
	pub fn new() -> Self {
		Self {
			attached_buffer: None,
			pending_attached_buffer: None,
			last_blit_rect: None,
			committed: false,
			blitted: false,
			cached_pixels: Vec::new(),
			cached_width: 0,
			cached_height: 0,
			pending_callbacks: Vec::new(),
			role_id: None,
			pending_damage: Vec::new(),
			attached_damage: Vec::new(),
		}
	}

	// Records that the given rect is damaged and needs a redraw.
	pub fn record_damage(&mut self, rect: Rectangle) {
		let mut can_replace_index = None;
		for (i, existing_rect) in self.pending_damage.iter().enumerate() {
			let (union, clean) = existing_rect.union(&rect);
			if clean {
				can_replace_index = Some((i, union));
				break;
			}
		}

		if let Some((i, union)) = can_replace_index {
			self.pending_damage[i] = union;
		} else {
			self.pending_damage.push(rect);
		}
	}

	pub fn mark_blitted(&mut self, connection: &Arc<UnixStream>) {
		self.blitted = true;

		for callback_id in self.pending_callbacks.drain(..) {
			let time = clock_gettime(ClockId::CLOCK_MONOTONIC).expect("Failed to get time");
			let ms = time.tv_sec() * 1000 + time.tv_nsec() / 1_000_000;
			let event = FrameCallbackEvent { time_msec: ms as u32 };
			event.write_as_packet(callback_id, connection).ok();
		}
	}
}

impl SubSystem for Surface {
	type Request = SurfaceRequest;
	const NAME: &'static str = "wl_surface";
}

wayland_interface!(Surface, SurfaceRequest {
  DestroyRequest::OPCODE => Destroy(DestroyRequest),
	AttachRequest::OPCODE => Attach(AttachRequest),
	FrameRequest::OPCODE => Frame(FrameRequest),
	CommitRequest::OPCODE => Commit(CommitRequest),
	DamageRequest::OPCODE => Damage(DamageRequest)
});

impl Command<Surface> for DestroyRequest {
	fn handle(self, _connection: &Arc<UnixStream>, _surface: &mut Surface) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::DestroySelf))
	}
}

impl Command<Surface> for AttachRequest {
	fn handle(self, _connection: &Arc<UnixStream>, surface: &mut Surface) -> WaylandResult<Option<ClientEffect>> {
		surface.pending_attached_buffer = if self.buffer_id == 0 {
			Some(None)
		} else {
			Some(Some((self.buffer_id, self.x, self.y)))
		};
		Ok(None)
	}
}

impl Command<Surface> for CommitRequest {
	fn handle(self, _connection: &Arc<UnixStream>, surface: &mut Surface) -> WaylandResult<Option<ClientEffect>> {
		if let Some(pending) = surface.pending_attached_buffer.take() {
			surface.attached_buffer = pending;
		}

		surface.attached_damage.append(&mut surface.pending_damage);
		surface.pending_damage.clear();

		if surface.attached_buffer.is_some() {
			surface.committed = true;
		} else {
			surface.committed = false;
			surface.last_blit_rect = None;
			surface.cached_pixels.clear();
			surface.cached_width = 0;
			surface.cached_height = 0;
		}

		surface.blitted = false;

		Ok(None)
	}
}

impl Command<Surface> for FrameRequest {
	fn handle(self, _connection: &Arc<UnixStream>, surface: &mut Surface) -> WaylandResult<Option<ClientEffect>> {
		surface.pending_callbacks.push(self.callback_id);
		Ok(None)
	}
}

impl Command<Surface> for DamageRequest {
	fn handle(self, _connection: &Arc<UnixStream>, surface: &mut Surface) -> WaylandResult<Option<ClientEffect>> {
		surface.record_damage(Rectangle::new(self.x, self.y, self.width, self.height));
		Ok(None)
	}
}
