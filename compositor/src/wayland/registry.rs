use std::{os::unix::net::UnixStream, sync::Arc};

use wayland::registry::BindRequest;
use wayland::seat::{CapabilitiesEvent, NameEvent};
use wayland::shm::FormatEvent;
use wayland::types::{WaylandEncodedString, WaylandPayload};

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
	display_geometry: DisplayGeometry,
}

impl Registry {
	pub fn new(display_geometry: DisplayGeometry) -> Self {
		Self { display_geometry }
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
		match self.interface.as_ref() {
			"wl_compositor" => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::Compositor(Compositor),
			))),
			"wl_shm" => {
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
			"xdg_wm_base" => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::XdgWmBase(XdgWmBase),
			))),
			"wl_seat" => {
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
			"wl_output" => {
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
			"zwlr_layer_shell_v1" => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::ZwlrLayerShellV1(ZwlrLayerShellV1),
			))),
			"qos_window_style_v1" => Ok(Some(ClientEffect::Register(
				self.new_id,
				SubsystemType::QosWindowStyleV1Shell(QosWindowStyleV1Shell),
			))),
			_ => Ok(None), // unrecognised interface, ignore for now
		}
	}
}
