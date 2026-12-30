use std::{os::unix::net::UnixStream, sync::Arc};

use wayland::qos_desktop_shell_v1::{
	DestroyRequest, GetWindowContentsRequest, GetWindowMetaDataRequest, RegisterShortcutRequest,
};

use crate::{
	keyboard::Modifiers,
	wayland::types::{ClientEffect, Command, SubSystem, SubsystemType, WaylandResult},
};

pub struct QosDesktopShellV1;

impl SubSystem for QosDesktopShellV1 {
	type Request = QosDesktopShellV1Request;
	const NAME: &'static str = "qos_desktop_shell_v1";
	const VERSION: u32 = 1;
}

wayland_interface!(QosDesktopShellV1, QosDesktopShellV1Request {
  DestroyRequest::OPCODE => Destroy(DestroyRequest),
  RegisterShortcutRequest::OPCODE => RegisterShortcut(RegisterShortcutRequest),
  GetWindowMetaDataRequest::OPCODE => GetWindowMetaData(GetWindowMetaDataRequest),
  GetWindowContentsRequest::OPCODE => GetWindowContents(GetWindowContentsRequest),
});

impl Command<QosDesktopShellV1> for DestroyRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_qos_desktop_shell_v1: &mut QosDesktopShellV1,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::DestroySelf))
	}
}

impl Command<QosDesktopShellV1> for RegisterShortcutRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_qos_desktop_shell_v1: &mut QosDesktopShellV1,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::Register(
			self.new_id,
			SubsystemType::QosDesktopShellV1Shortcut(QosDesktopShellV1Shortcut {
				keycode: self.keycode,
				modifiers: Modifiers::from_bits_truncate(self.modifiers),
			}),
		)))
	}
}

impl Command<QosDesktopShellV1> for GetWindowMetaDataRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_qos_desktop_shell_v1: &mut QosDesktopShellV1,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::GetWindowMetaData))
	}
}

impl Command<QosDesktopShellV1> for GetWindowContentsRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_qos_desktop_shell_v1: &mut QosDesktopShellV1,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::GetWindowContents))
	}
}

pub struct QosDesktopShellV1Shortcut {
	pub keycode: u32,
	pub modifiers: Modifiers,
}

impl SubSystem for QosDesktopShellV1Shortcut {
	type Request = QosDesktopShellV1ShortcutRequest;
	const NAME: &'static str = "qos_desktop_shell_v1_shortcut";
	const VERSION: u32 = 1;
}

wayland_interface!(QosDesktopShellV1Shortcut, QosDesktopShellV1ShortcutRequest {
  DestroyRequest::OPCODE => Destroy(DestroyRequest),
});

impl Command<QosDesktopShellV1Shortcut> for DestroyRequest {
	fn handle(
		self,
		_connection: &Arc<UnixStream>,
		_qos_desktop_shell_v1: &mut QosDesktopShellV1Shortcut,
	) -> WaylandResult<Option<ClientEffect>> {
		Ok(Some(ClientEffect::DestroySelf))
	}
}
