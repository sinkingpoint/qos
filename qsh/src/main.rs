mod buffer;
mod parser;
mod process;
mod shell;

use std::{
	io::{stderr, stdin},
	os::fd::{AsFd, AsRawFd},
};

use common::obs::assemble_logger;
use nix::{
	sys::{
		signal::{signal, SigHandler},
		termios::{tcgetattr, tcsetattr, LocalFlags, SetArg},
	},
	unistd,
};

use shell::Shell;
use slog::error;

fn main() {
	let logger = assemble_logger(stderr());
	let reader = stdin();

	if !isatty(&reader) {
		error!(logger, "stdin is not a tty");
		return;
	}

	// We're an interactive job-control shell, so ignore the signals that the terminal would otherwise use to
	// interrupt or stop us. In particular, SIGTTOU must be ignored so that we can take the terminal back with
	// `tcsetpgrp` while we're in the background. Children reset these to their defaults before `exec`.
	for sig in process::JOB_CONTROL_SIGNALS {
		// Safety: we're installing SIG_IGN, not a custom handler, so there are no async-signal-safety concerns.
		if let Err(e) = unsafe { signal(sig, SigHandler::SigIgn) } {
			error!(logger, "Error ignoring {}: {}", sig, e);
			return;
		}
	}

	let mut attrs = match tcgetattr(&reader) {
		Ok(attrs) => attrs,
		Err(e) => {
			error!(&logger, "Error getting terminal attributes: {}", e);
			return;
		}
	};

	let old_attrs = attrs.clone();

	// Disable "Canonical mode" and "Echo".
	// Canonical mode means that the terminal will buffer input until a newline is received, this allows us to read input one char at a time.
	// Echo means that the terminal will print input back to the user, this allows us to read input without the user seeing it.
	attrs.local_flags &= !(LocalFlags::ICANON | LocalFlags::ECHO);

	if let Err(e) = tcsetattr(&reader, SetArg::TCSANOW, &attrs) {
		error!(logger, "Error setting terminal attributes: {}", e);
		return;
	}

	let mut shell = Shell::new(Some(old_attrs));
	shell.run();
}

fn isatty<T: AsFd>(fd: T) -> bool {
	unistd::isatty(fd.as_fd().as_raw_fd()).unwrap_or(false)
}
