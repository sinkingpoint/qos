use bytestruct_derive::ByteStruct;

use crate::wayland_payload;

#[derive(Debug, ByteStruct)]
pub struct DestroyRequest;

wayland_payload!(DestroyRequest, opcode = 0);

#[derive(Debug, ByteStruct)]
pub struct GetWindowShapeRequest {
	pub new_id: u32,
	pub toplevel_id: u32,
}

wayland_payload!(GetWindowShapeRequest, opcode = 1);

#[derive(Debug, ByteStruct)]
pub struct SetWindowCornerRadiusRequest {
	pub radius: u32,
}

wayland_payload!(SetWindowCornerRadiusRequest, opcode = 1);
