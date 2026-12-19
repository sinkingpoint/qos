use std::{fs, io, str::FromStr};

use clap::Command;

fn main() {
	let app = Command::new("ps");

	let pids = fs::read_dir("/proc").unwrap();
	for pid in pids {
		let pid = pid.unwrap().file_name().into_string().unwrap();
		if let Ok(pid) = pid.parse::<u32>() {
			let stat_path = format!("/proc/{}/stat", pid);
			if let Ok(stat) = fs::read_to_string(stat_path) {
				match ProcStatOutput::parse(stat) {
					Ok(output) => {
						println!("{:?}", output);
					}
					Err(e) => {
						eprintln!("Failed to parse /proc/{}/stat: {}", pid, e);
					}
				}
			}
		}
	}
}

#[derive(Debug, Clone, Copy, Default)]
enum ProcStatState {
	#[default]
	Running,
	Sleeping,
	UninterruptableWait,
	Zombie,
	Stopped,
	Dead,
	WakeKill,
	Waking,
	Parked,
	Idle,
}

impl FromStr for ProcStatState {
	type Err = ParseError;

	fn from_str(s: &str) -> Result<Self, Self::Err> {
		match s {
			"R" => Ok(ProcStatState::Running),
			"S" => Ok(ProcStatState::Sleeping),
			"D" => Ok(ProcStatState::UninterruptableWait),
			"Z" => Ok(ProcStatState::Zombie),
			"T" => Ok(ProcStatState::Stopped),
			"t" => Ok(ProcStatState::Stopped),
			"X" => Ok(ProcStatState::Dead),
			"x" => Ok(ProcStatState::Dead),
			"K" => Ok(ProcStatState::WakeKill),
			"W" => Ok(ProcStatState::Waking),
			"P" => Ok(ProcStatState::Parked),
			"I" => Ok(ProcStatState::Idle),
			_ => Err(ParseError::InvalidData(format!("Unknown process state: {}", s))),
		}
	}
}

#[derive(Debug, Clone, Default)]
struct ProcStatOutput {
	pid: i32,
	comm: String,
	state: ProcStatState,
	ppid: i32,
	pgrp: i32,
	session: i32,
	tty_number: i32,
	tpgid: i32,
	flags: u32,
	minor_faults: u64,
	child_minor_faults: u64,
	major_faults: u64,
	child_major_faults: u64,
	user_mode_time: u64,
	kernel_mode_time: u64,
	child_user_mode_time: u64,
	child_kernel_mode_time: u64,
	priority: i64,
	nice: i64,
	num_threads: i64,
	itreal_value: i64,
	start_time: u64,
	virtual_memory_size: u64,
	resident_set_size: u64,
	rss_limit: u64,
	start_code: u64,
	end_code: u64,
	start_stack: u64,
	kernel_stack_pointer: u64,
	kernel_instruction_pointer: u64,
	pending_signals: u64,
	blocked_signals: u64,
	ignored_signals: u64,
	caught_signals: u64,
	wait_channel: u64,
	number_of_pages_in_swap: u64,
	number_of_child_pages_in_swap: u64,
	exit_signal: u32,
	processor: u32,
	real_time_priority: u32,
	scheduling_policy: u32,
	block_io_ticks: u128,
	guest_time: u64,
	child_guest_time: u64,
	start_data_address: u64,
	end_data_address: u64,
	start_brk_address: u64,
	arg_start_address: u64,
	arg_end_address: u64,
	env_start_address: u64,
	env_end_address: u64,
	exit_code: i32,
}

impl ProcStatOutput {
	fn parse<T: AsRef<str>>(line: T) -> Result<Self, ParseError> {
		let mut parser = StringParser::new(line.as_ref());
		let pid = parser
			.consume_until_whitespace()?
			.parse::<i32>()
			.map_err(|e| ParseError::InvalidData(format!("Failed to parse pid: {}", e)))?;

		parser.consume_literal("(")?;
		let end_bracket_pos = line.as_ref().rfind(")");
		if end_bracket_pos.is_none() {
			return Err(ParseError::InvalidData(
				"Failed to find closing parenthesis for comm".to_string(),
			));
		}
		let comm = parser.consume_until(end_bracket_pos.unwrap())?.to_string();
		parser.consume_literal(") ")?;

		Ok(Self {
			pid,
			comm,
			state: ProcStatState::from_str(parser.consume_until_whitespace()?.trim())?,
			ppid: parser.consume_until_whitespace()?.parse::<i32>()?,
			pgrp: parser.consume_until_whitespace()?.parse::<i32>()?,
			session: parser.consume_until_whitespace()?.parse::<i32>()?,
			tty_number: parser.consume_until_whitespace()?.parse::<i32>()?,
			tpgid: parser.consume_until_whitespace()?.parse::<i32>()?,
			flags: parser.consume_until_whitespace()?.parse::<u32>()?,
			minor_faults: parser.consume_until_whitespace()?.parse::<u64>()?,
			child_minor_faults: parser.consume_until_whitespace()?.parse::<u64>()?,
			major_faults: parser.consume_until_whitespace()?.parse::<u64>()?,
			child_major_faults: parser.consume_until_whitespace()?.parse::<u64>()?,
			user_mode_time: parser.consume_until_whitespace()?.parse::<u64>()?,
			kernel_mode_time: parser.consume_until_whitespace()?.parse::<u64>()?,
			child_user_mode_time: parser.consume_until_whitespace()?.parse::<u64>()?,
			child_kernel_mode_time: parser.consume_until_whitespace()?.parse::<u64>()?,
			priority: parser.consume_until_whitespace()?.parse::<i64>()?,
			nice: parser.consume_until_whitespace()?.parse::<i64>()?,
			num_threads: parser.consume_until_whitespace()?.parse::<i64>()?,
			itreal_value: parser.consume_until_whitespace()?.parse::<i64>()?,
			start_time: parser.consume_until_whitespace()?.parse::<u64>()?,
			virtual_memory_size: parser.consume_until_whitespace()?.parse::<u64>()?,
			resident_set_size: parser.consume_until_whitespace()?.parse::<u64>()?,
			rss_limit: parser.consume_until_whitespace()?.parse::<u64>()?,
			start_code: parser.consume_until_whitespace()?.parse::<u64>()?,
			end_code: parser.consume_until_whitespace()?.parse::<u64>()?,
			start_stack: parser.consume_until_whitespace()?.parse::<u64>()?,
			kernel_stack_pointer: parser.consume_until_whitespace()?.parse::<u64>()?,
			kernel_instruction_pointer: parser.consume_until_whitespace()?.parse::<u64>()?,
			pending_signals: parser.consume_until_whitespace()?.parse::<u64>()?,
			blocked_signals: parser.consume_until_whitespace()?.parse::<u64>()?,
			ignored_signals: parser.consume_until_whitespace()?.parse::<u64>()?,
			caught_signals: parser.consume_until_whitespace()?.parse::<u64>()?,
			wait_channel: parser.consume_until_whitespace()?.parse::<u64>()?,
			number_of_pages_in_swap: parser.consume_until_whitespace()?.parse::<u64>()?,
			number_of_child_pages_in_swap: parser.consume_until_whitespace()?.parse::<u64>()?,
			exit_signal: parser.consume_until_whitespace()?.parse::<u32>()?,
			processor: parser.consume_until_whitespace()?.parse::<u32>()?,
			real_time_priority: parser.consume_until_whitespace()?.parse::<u32>()?,
			scheduling_policy: parser.consume_until_whitespace()?.parse::<u32>()?,
			block_io_ticks: parser.consume_until_whitespace()?.parse::<u128>()?,
			guest_time: parser.consume_until_whitespace()?.parse::<u64>()?,
			child_guest_time: parser.consume_until_whitespace()?.parse::<u64>()?,
			start_data_address: parser.consume_until_whitespace()?.parse::<u64>()?,
			end_data_address: parser.consume_until_whitespace()?.parse::<u64>()?,
			start_brk_address: parser.consume_until_whitespace()?.parse::<u64>()?,
			arg_start_address: parser.consume_until_whitespace()?.parse::<u64>()?,
			arg_end_address: parser.consume_until_whitespace()?.parse::<u64>()?,
			env_start_address: parser.consume_until_whitespace()?.parse::<u64>()?,
			env_end_address: parser.consume_until_whitespace()?.parse::<u64>()?,
			exit_code: parser.consume_until_whitespace()?.parse::<i32>()?,
		})
	}
}

#[derive(thiserror::Error, Debug)]
enum ParseError {
	#[error("Invalid data: {0}")]
	InvalidData(String),
}

impl From<io::Error> for ParseError {
	fn from(err: io::Error) -> Self {
		ParseError::InvalidData(err.to_string())
	}
}

impl From<std::num::ParseIntError> for ParseError {
	fn from(err: std::num::ParseIntError) -> Self {
		ParseError::InvalidData(err.to_string())
	}
}

struct StringParser<'a> {
	data: &'a str,
	position: usize,
}

impl StringParser<'_> {
	fn new(data: &str) -> StringParser<'_> {
		StringParser { data, position: 0 }
	}

	fn consume_whitespace(&mut self) {
		while let Some(c) = self.data[self.position..].chars().next() {
			if c.is_whitespace() {
				self.position += c.len_utf8();
			} else {
				break;
			}
		}
	}

	fn consume_literal(&mut self, literal: &str) -> Result<(), ParseError> {
		if self.data[self.position..].starts_with(literal) {
			self.position += literal.len();
			Ok(())
		} else {
			Err(ParseError::InvalidData(format!("Expected literal '{}'", literal)))
		}
	}

	fn consume_until(&mut self, pos: usize) -> Result<&str, ParseError> {
		if pos < self.position || pos > self.data.len() {
			return Err(ParseError::InvalidData(format!("Position {} is out of bounds", pos)));
		}
		let result = &self.data[self.position..pos];
		self.position = pos;
		Ok(result)
	}

	fn consume_until_whitespace(&mut self) -> Result<&str, ParseError> {
		let start: usize = self.position;
		while let Some(c) = self.data[self.position..].chars().next() {
			if c.is_whitespace() {
				break;
			}
			self.position += c.len_utf8();
		}
		if start == self.position {
			Err(ParseError::InvalidData("Expected non-whitespace characters".into()))
		} else {
			let result = &self.data[start..self.position];
			self.consume_whitespace();
			Ok(result)
		}
	}
}
