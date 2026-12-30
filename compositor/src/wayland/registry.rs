use std::{os::unix::net::UnixStream, sync::Arc};

use wayland::display::ERROR_INVALID_OBJECT;
use wayland::registry::BindRequest;
use wayland::seat::{CapabilitiesEvent, NameEvent};
use wayland::shm::FormatEvent;
use wayland::types::{WaylandEncodedString, WaylandPayload};

use crate::wayland::qos_desktop_shell_v1::QosDesktopShellV1;
use crate::wayland::{
	DisplayGeometry,
	compositor::Compositor,
	output::{DoneEvent, Output},
	qos_window_style_v1::QosWindowStyleV1Shell,
	seat::{Seat, SeatCapabilities},
	shm::SharedMemory,
	types::{ClientEffect, Command, SubSystem, SubsystemType, WaylandError, WaylandResult},
	xdg_wm_base::XdgWmBase,
	zwlr_layer_shell_v1::ZwlrLayerShellV1,
};

/// There's only ever one seat, so it gets the conventional name for the first one.
const SEAT_NAME: &str = "seat0";

pub struct Registry {
	id: u32,
	globals: Vec<(&'static str, u32)>,
	display_geometry: DisplayGeometry,
}

impl Registry {
	pub fn new(id: u32, globals: Vec<(&'static str, u32)>, display_geometry: DisplayGeometry) -> Self {
		Self {
			id,
			globals,
			display_geometry,
		}
	}

	/// Checks that a bind is for a global we advertised, at a version we support.
	fn validate_bind(&self, bind: &BindRequest) -> WaylandResult<()> {
		let error = |message: String| WaylandError::ProtocolError {
			object_id: self.id,
			code: ERROR_INVALID_OBJECT,
			message,
		};

		let Some((interface, version)) = self.globals.get(bind.name as usize) else {
			return Err(error(format!("invalid global {}", bind.name)));
		};

		if *interface != bind.interface.as_str() {
			return Err(error(format!(
				"invalid interface for global {}: have {}, wanted {}",
				bind.name,
				interface,
				bind.interface.as_str()
			)));
		}

		if bind.version == 0 || bind.version > *version {
			return Err(error(format!(
				"invalid version for global {} ({}): have {}, wanted {}",
				interface, bind.name, version, bind.version
			)));
		}

		Ok(())
	}
}

impl SubSystem for Registry {
	type Request = RegistryRequest;
	const NAME: &'static str = "wl_registry";
}

wayland_interface!(Registry, RegistryRequest {
  BindRequest::OPCODE => Bind(BindRequest),
});

impl Command<Registry> for BindRequest {
	fn handle(self, connection: &Arc<UnixStream>, registry: &mut Registry) -> WaylandResult<Option<ClientEffect>> {
		registry.validate_bind(&self)?;

		match self.interface.as_ref() {
			Compositor::NAME => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::Compositor(Compositor),
			))),
			SharedMemory::NAME => {
				FormatEvent { format: 0 }
					.write_as_packet(self.new_id, connection)
					.map_err(WaylandError::IOError)?;
				FormatEvent { format: 1 }
					.write_as_packet(self.new_id, connection)
					.map_err(WaylandError::IOError)?;
				Ok(Some(ClientEffect::Register(
					self.new_id,
					SubsystemType::SharedMemory(SharedMemory),
				)))
			}
			XdgWmBase::NAME => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::XdgWmBase(XdgWmBase),
			))),
			Seat::NAME => {
				CapabilitiesEvent {
					capabilities: (SeatCapabilities::KEYBOARD | SeatCapabilities::POINTER).bits(),
				}
				.write_as_packet(self.new_id, connection)?;

				// The name event only exists from version 2, so older clients wouldn't know what it is.
				if self.version >= 2 {
					NameEvent {
						name: WaylandEncodedString(SEAT_NAME.to_string()),
					}
					.write_as_packet(self.new_id, connection)?;
				}

				Ok(Some(ClientEffect::Register(
					self.new_id,
					SubsystemType::Seat(Seat { version: self.version }),
				)))
			}
			Output::NAME => {
				registry
					.display_geometry
					.geometry_event()
					.write_as_packet(self.new_id, connection)?;
				registry
					.display_geometry
					.mode_event()
					.write_as_packet(self.new_id, connection)?;
				DoneEvent.write_as_packet(self.new_id, connection)?;
				Ok(Some(ClientEffect::Register(self.new_id, SubsystemType::Output(Output))))
			}
			ZwlrLayerShellV1::NAME => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::ZwlrLayerShellV1(ZwlrLayerShellV1),
			))),
			QosWindowStyleV1Shell::NAME => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::QosWindowStyleV1Shell(QosWindowStyleV1Shell),
			))),
			QosDesktopShellV1::NAME => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::QosDesktopShellV1(QosDesktopShellV1),
			))),
			_ => Ok(None), // unrecognised interface, ignore for now
		}
	}
}
