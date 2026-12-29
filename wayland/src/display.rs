use bytestruct_derive::ByteStruct;

use crate::{types::WaylandEncodedString, wayland_payload};

pub const WL_DISPLAY_OBJECT_ID: u32 = 1;

#[derive(Debug, ByteStruct)]
pub struct SyncRequest {
	pub callback_id: u32,
}

wayland_payload!(SyncRequest, opcode = 0);

#[derive(Debug, ByteStruct)]
pub struct GetRegistryRequest {
	pub registry_id: u32,
}

wayland_payload!(GetRegistryRequest, opcode = 1);

/// A fatal error, caused by the client breaking the protocol. The compositor disconnects the client after sending it.
#[derive(Debug, ByteStruct)]
pub struct ErrorEvent {
	/// The object the bad request was sent to.
	pub object_id: u32,
	pub code: u32,
	pub message: WaylandEncodedString,
}

wayland_payload!(ErrorEvent, opcode = 0);

/// wl_display's error codes, for `ErrorEvent::code`.
pub const ERROR_INVALID_OBJECT: u32 = 0;
pub const ERROR_INVALID_METHOD: u32 = 1;
pub const ERROR_NO_MEMORY: u32 = 2;
pub const ERROR_IMPLEMENTATION: u32 = 3;
