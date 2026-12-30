use bytestruct_derive::ByteStruct;

use crate::{
	types::{WaylandEncodedString, WithFd},
	wayland_payload,
};

/// qos_desktop_shell_v1's error codes, for wl_display.error.
/// Another client, or this one, has already bound the shell. Only one desktop can run at a time.
pub const ERROR_ALREADY_BOUND: u32 = 0;

/// Bits in `WindowMetaDataEvent::flags`.
/// The window has keyboard focus.
pub const WINDOW_FLAG_ACTIVE: u32 = 0x1;

pub const SHORTCUT_TRIGGER_PRESS: u32 = 0x1;
pub const SHORTCUT_TRIGGER_RELEASE: u32 = 0x2;

#[derive(Debug, ByteStruct)]
pub struct DestroyRequest;

wayland_payload!(DestroyRequest, opcode = 0);

#[derive(Debug, ByteStruct)]
pub struct RegisterShortcutRequest {
	pub new_id: u32,
	/// The modifiers that must be held, exactly: the same bits as wl_keyboard.modifiers' `depressed` (Shift 0x01,
	/// Control 0x04, Mod1/Alt 0x08, Mod4/Super 0x40, ...). Zero for a key on its own.
	pub modifiers: u32,
	/// The evdev keycode, as in wl_keyboard.key.
	pub keycode: u32,
	pub trigger: u32,
}

wayland_payload!(RegisterShortcutRequest, opcode = 1);

#[derive(Debug, ByteStruct)]
pub struct GetWindowMetaDataRequest;
wayland_payload!(GetWindowMetaDataRequest, opcode = 2);

#[derive(Debug, ByteStruct)]
pub struct GetWindowContentsRequest;
wayland_payload!(GetWindowContentsRequest, opcode = 3);

#[derive(Debug, ByteStruct)]
pub struct ActivateWindowRequest {
	window_id: u32,
}
wayland_payload!(ActivateWindowRequest, opcode = 4);

#[derive(Debug, ByteStruct)]
pub struct WindowMetaDataEvent {
	pub window_id: u32,
	pub title: WaylandEncodedString,
	pub app_id: WaylandEncodedString,
	pub x: i32,
	pub y: i32,
	pub width: i32,
	pub height: i32,
	pub corner_radius: u32,
	pub flags: u32,
}
wayland_payload!(WindowMetaDataEvent, opcode = 0);

#[derive(Debug, ByteStruct)]
pub struct WindowMetaDataDoneEvent;
wayland_payload!(WindowMetaDataDoneEvent, opcode = 1);

#[derive(Debug, ByteStruct)]
pub struct WindowContentsEvent {
	pub window_id: u32,
	pub width: i32,
	pub height: i32,
	pub stride: i32,
	pub format: u32,
}
wayland_payload!(WindowContentsEvent, opcode = 2);
#[derive(Debug, ByteStruct)]
pub struct WindowContentDoneEvent;
wayland_payload!(WindowContentDoneEvent, opcode = 3);

crate::wayland_client_events!(DesktopShellEvent {
	WindowMetaDataEvent::OPCODE => MetaData(WindowMetaDataEvent),
	WindowMetaDataDoneEvent::OPCODE => MetaDataDone(WindowMetaDataDoneEvent),
  WindowContentsEvent::OPCODE => Contents(WithFd<WindowContentsEvent>),
	WindowContentDoneEvent::OPCODE => ContentsDone(WindowContentDoneEvent),
});

#[derive(Debug, ByteStruct)]
pub struct PressedEvent;

wayland_payload!(PressedEvent, opcode = 0);

#[derive(Debug, ByteStruct)]
pub struct ReleasedEvent;

wayland_payload!(ReleasedEvent, opcode = 1);

crate::wayland_client_events!(DesktopShellShortcutEvent {
	PressedEvent::OPCODE => Pressed(PressedEvent),
	ReleasedEvent::OPCODE => Released(ReleasedEvent),
});
