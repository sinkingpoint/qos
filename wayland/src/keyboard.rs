use bytestruct::LengthPrefixedVec;
use bytestruct_derive::ByteStruct;

use crate::types::WithFd;
use crate::wayland_payload;

#[derive(Debug, ByteStruct)]
pub struct DestroyRequest;

wayland_payload!(DestroyRequest, opcode = 0);

#[derive(Debug, ByteStruct)]
pub struct KeyMapEvent {
	pub format: u32,
	pub size: u32,
}

wayland_payload!(KeyMapEvent, opcode = 0);

#[derive(Debug, ByteStruct)]
pub struct KeyEnterEvent {
	pub serial: u32,
	pub surface_id: u32,
	pub keys: LengthPrefixedVec<u32, u32>,
}

wayland_payload!(KeyEnterEvent, opcode = 1);

#[derive(Debug, ByteStruct)]
pub struct KeyLeaveEvent {
	pub serial: u32,
	pub surface_id: u32,
}

wayland_payload!(KeyLeaveEvent, opcode = 2);

#[derive(Debug, ByteStruct)]
pub struct KeyEvent {
	pub serial: u32,
	pub time: u32,
	pub key: u32,
	pub state: u32,
}

wayland_payload!(KeyEvent, opcode = 3);

#[derive(Debug, ByteStruct)]
pub struct ModifiersEvent {
	pub serial: u32,
	pub depressed: u32,
	pub latched: u32,
	pub locked: u32,
	pub group: u32,
}

wayland_payload!(ModifiersEvent, opcode = 4);

#[derive(Debug, ByteStruct)]
pub struct RepeatInfo {
	pub rate: i32,
	pub delay: i32,
}

wayland_payload!(RepeatInfo, opcode = 5);

crate::wayland_client_events!(KeyboardEvent {
	KeyMapEvent::OPCODE    => KeyMap(WithFd<KeyMapEvent>),
	KeyEnterEvent::OPCODE  => Enter(KeyEnterEvent),
	KeyLeaveEvent::OPCODE  => Leave(KeyLeaveEvent),
	KeyEvent::OPCODE       => Key(KeyEvent),
	ModifiersEvent::OPCODE => Modifiers(ModifiersEvent),
	RepeatInfo::OPCODE => Repeat(RepeatInfo),
});
