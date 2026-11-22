use std::{ffi::CString, io};

use nix::{
	errno::Errno,
	sys::{
		signal::{signal, SigHandler, Signal},
		wait::{waitid, Id, WaitPidFlag, WaitStatus},
	},
	unistd::{close, dup2, execvp, fork, getpgrp, getpid, setpgid, tcsetpgrp, ForkResult, Pid},
};

/// Signals that the shell ignores for itself, and that children reset to their default before `exec`.
/// Ignored signals are inherited across `exec`, so without the reset Ctrl-C (SIGINT) etc. would do nothing
/// to the commands we run.
pub const JOB_CONTROL_SIGNALS: [Signal; 6] = [
	Signal::SIGHUP,
	Signal::SIGINT,
	Signal::SIGQUIT,
	Signal::SIGTSTP,
	Signal::SIGTTIN,
	Signal::SIGTTOU,
];

use common::io::{IOTriple, STDERR_FD, STDIN_FD, STDOUT_FD};

use thiserror::Error;

/// The exit code of a process.
#[derive(Debug, Clone, Copy)]
pub enum ExitCode {
	/// The process exited successfully with the given exit code.
	/// Exitting sucessfully doesn't necessarily mean the program didn't fail,
	/// it just means that the program exited with its own exit code.
	Success(i32),

	/// The process was terminated with the given error code.
	Err(Errno),
}

impl From<io::Error> for ExitCode {
	fn from(e: io::Error) -> Self {
		ExitCode::Err(Errno::from_i32(e.raw_os_error().unwrap_or(1)))
	}
}

/// The state of a process.
#[derive(Debug)]
pub enum ProcessState {
	/// The process has not been started.
	Unstarted,

	/// The process is currently running.
	Running(Pid),

	/// The process has terminated.
	Terminated(ExitCode),
}

// A process that can be started and waited on.
#[derive(Debug)]
pub struct Process {
	pub argv: Vec<String>,
	pub state: ProcessState,
}

impl Process {
	pub fn new(argv: Vec<String>) -> Self {
		Process {
			argv,
			state: ProcessState::Unstarted,
		}
	}

	/// `exec` the process, replacing the current process with the new process.
	/// Because this function is always called in a child process, any persistent state set here will be lost.
	fn exec(&self, triple: IOTriple) {
		// Restore default signal dispositions that the shell (or the Rust runtime, for SIGPIPE) set to ignored.
		for sig in JOB_CONTROL_SIGNALS.into_iter().chain([Signal::SIGPIPE]) {
			// Safety: we're installing SIG_DFL, not a custom handler.
			unsafe { signal(sig, SigHandler::SigDfl) }.unwrap();
		}

		if triple.stdin != STDIN_FD {
			dup2(triple.stdin, STDIN_FD).unwrap();
			close(triple.stdin).unwrap();
		}

		if triple.stdout != STDOUT_FD {
			dup2(triple.stdout, STDOUT_FD).unwrap();
			close(triple.stdout).unwrap();
		}

		if triple.stderr != STDERR_FD {
			dup2(triple.stderr, STDERR_FD).unwrap();
			close(triple.stderr).unwrap();
		}

		let filename = CString::new(self.argv[0].as_str()).unwrap();
		let args: Vec<CString> = self
			.argv
			.iter()
			.map(|arg| CString::new(arg.as_str()).unwrap())
			.collect();

		let Err(e) = execvp(&filename, &args);
		if e == Errno::ENOENT {
			std::process::exit(127);
		}

		std::process::exit(e as i32);
	}

	pub fn handle_wait_status(&mut self, status: WaitStatus) {
		match status {
			WaitStatus::Exited(_, code) => {
				self.state = ProcessState::Terminated(ExitCode::Success(code));
				if code == 127 {
					eprintln!("qsh: {}: command not found", self.argv[0]);
				}
			}
			WaitStatus::Signaled(_, signal, _) => {
				self.state = ProcessState::Terminated(ExitCode::Err(Errno::from_i32(signal as i32)));
			}
			WaitStatus::Stopped(_, signal) => {
				self.state = ProcessState::Terminated(ExitCode::Err(Errno::from_i32(signal as i32)));
			}
			_ => {}
		}
	}

	/// Start the process in a new child process.
	pub fn start(&mut self, pgid: Option<Pid>, triple: IOTriple) -> nix::Result<()> {
		unsafe {
			match fork() {
				Ok(ForkResult::Parent { child }) => {
					if let Some(pgid) = pgid {
						if let Err(e) = setpgid(child, pgid) {
							if e != Errno::EACCES {
								return Err(e);
							}
						}
					} else {
						if let Err(e) = setpgid(child, child) {
							if e != Errno::EACCES {
								return Err(e);
							}
						}
					}
					self.state = ProcessState::Running(child);
				}
				Ok(ForkResult::Child) => {
					let pid = getpid();
					if let Some(pgid) = pgid {
						setpgid(pid, pgid).expect("failed to set pgid");
					} else {
						setpgid(pid, pid).expect("failed to set pgid");
					}
					tcsetpgrp(STDIN_FD, getpgrp()).expect("failed to setpgrp");
					self.exec(triple);
				}
				Err(e) => {
					self.state = ProcessState::Terminated(ExitCode::Err(e));
				}
			}
		}

		Ok(())
	}
}

#[derive(Debug, Error)]
pub enum WaitError {
	#[error("Process is not running")]
	NotRunning,

	#[error("Nix error: {0}")]
	Nix(#[from] nix::Error),

	#[error("IO error: {0}")]
	IO(#[from] io::Error),
}

/// The state of a pipeline of processes.
#[derive(Debug)]
pub enum PipelineState {
	Unstarted,
	// The process group ID of the pipeline.
	Running(Pid),
	Terminated,
}

/// A pipeline of processes.
pub struct ProcessPipeline {
	pub processes: Vec<Process>,
	pub status: PipelineState,
}

impl ProcessPipeline {
	pub fn new(processes: Vec<Process>) -> Self {
		ProcessPipeline {
			processes,
			status: PipelineState::Unstarted,
		}
	}

	// Execute the pipeline, starting each process in the pipeline.
	pub fn execute(&mut self, triple: IOTriple) -> Result<(), WaitError> {
		let (last, rest) = self.processes.split_last_mut().expect("BUG: empty commands");
		let mut triple = triple;
		let mut pgid = None;
		for command in rest.iter_mut() {
			let (read, write) = triple.pipe()?;
			command.start(pgid, write)?;

			// The process group ID of the pipeline will be the pgid of the first process in the pipeline.
			if pgid.is_none() {
				match command.state {
					ProcessState::Running(pid) => pgid = Some(pid),
					_ => return Err(WaitError::NotRunning),
				}
			}

			// Close any pipe file descriptors, because they've been moved into the child process.
			if write.stdin != STDIN_FD {
				close(write.stdin)?;
			}

			if write.stdout != STDOUT_FD {
				close(write.stdout)?;
			}

			if write.stderr != STDERR_FD {
				close(write.stderr)?;
			}

			triple = read;
		}

		last.start(pgid, triple)?;
		if pgid.is_none() {
			match last.state {
				ProcessState::Running(pid) => pgid = Some(pid),
				_ => return Err(WaitError::NotRunning),
			}
		}

		self.status = PipelineState::Running(pgid.unwrap());
		Ok(())
	}

	/// Returns true if all processes in the pipeline have finished.
	pub fn has_terminated(&self) -> bool {
		self.processes
			.iter()
			.all(|p| matches!(p.state, ProcessState::Terminated(_)))
	}

	fn get_process_by_id(&mut self, pid: Pid) -> Option<&mut Process> {
		self.processes.iter_mut().find(|p| match p.state {
			ProcessState::Running(pgid) => pgid == pid,
			_ => false,
		})
	}

	pub fn get_exit_code(&self) -> Option<ExitCode> {
		if let PipelineState::Terminated = self.status {
			if let Some(process) = self.processes.last() {
				match process.state {
					ProcessState::Terminated(code) => return Some(code),
					_ => {
						panic!("BUG: the process is terminated, but the processes are not");
					}
				}
			}
		}

		None
	}

	pub fn wait(&mut self) -> Result<(), WaitError> {
		let pgid = match self.status {
			PipelineState::Running(pgid) => pgid,
			_ => return Err(WaitError::NotRunning),
		};

		let result = self.wait_for_group(pgid);

		// Always take the terminal back, even if waiting failed, otherwise the shell is left in the background.
		let handback = tcsetpgrp(STDIN_FD, getpgrp());

		result?;
		handback?;
		self.status = PipelineState::Terminated;
		Ok(())
	}

	fn wait_for_group(&mut self, pgid: Pid) -> Result<(), WaitError> {
		while !self.has_terminated() {
			let status = waitid(Id::PGid(pgid), WaitPidFlag::__WALL | WaitPidFlag::WEXITED)?;
			if let Some(pid) = status.pid() {
				match self.get_process_by_id(pid) {
					Some(process) => process.handle_wait_status(status),
					None => {
						// This should never happen, because we only wait on processes in the pipeline.
						panic!("BUG: process not found");
					}
				}
			}
		}

		Ok(())
	}
}
