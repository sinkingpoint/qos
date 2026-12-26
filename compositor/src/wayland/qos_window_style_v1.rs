use std::{os::unix::net::UnixStream, sync::Arc};

use wayland::qos_window_style_v1::{DestroyRequest, GetWindowShapeRequest, SetWindowCornerRadiusRequest};

use crate::wayland::types::{ClientEffect, Command, SubSystem, SubsystemType, WaylandResult};

pub struct QosWindowStyleV1Shell;

impl SubSystem for QosWindowStyleV1Shell {
	type Request = QosWindowStyleV1ShellRequest;
	const NAME: &'static str = "qos_window_style_v1";
	const VERSION: u32 = 1;
}

wayland_interface!(QosWindowStyleV1Shell, QosWindowStyleV1ShellRequest {
  DestroyRequest::OPCODE => Destroy(DestroyRequest),
	GetWindowShapeRequest::OPCODE => GetWindowShape(GetWindowShapeRequest)
});

impl Command<QosWindowStyleV1Shell> for DestroyRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_qos_window_style_v1: &mut QosWindowStyleV1Shell,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::DestroySelf))
	}
}

impl Command<QosWindowStyleV1Shell> for GetWindowShapeRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_subsystem: &mut QosWindowStyleV1Shell,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::Register(
			self.new_id,
			SubsystemType::QosWindowStyleV1WindowShape(QosWindowStyleV1WindowShape {
				toplevel_id: self.toplevel_id,
				corner_radius: 0,
			}),
		)))
	}
}

pub struct QosWindowStyleV1WindowShape {
	pub toplevel_id: u32,
	pub corner_radius: u32,
}

impl SubSystem for QosWindowStyleV1WindowShape {
	type Request = QosWindowStyleV1WindowShapeRequest;
	const NAME: &'static str = "qos_window_style_v1_window_shape";
	const VERSION: u32 = 1;
}

wayland_interface!(QosWindowStyleV1WindowShape, QosWindowStyleV1WindowShapeRequest {
  DestroyRequest::OPCODE => Destroy(DestroyRequest),
  SetWindowCornerRadiusRequest::OPCODE => SetCornerRadius(SetWindowCornerRadiusRequest),
});

impl Command<QosWindowStyleV1WindowShape> for DestroyRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_qos_window_style_v1: &mut QosWindowStyleV1WindowShape,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::DestroySelf))
	}
}

impl Command<QosWindowStyleV1WindowShape> for SetWindowCornerRadiusRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		subsystem: &mut QosWindowStyleV1WindowShape,
	) -> WaylandResult<Option<ClientEffect>> {
		subsystem.corner_radius = self.radius;
		Ok(None)
	}
}
