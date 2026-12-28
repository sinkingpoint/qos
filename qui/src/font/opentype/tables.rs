use std::{
	fmt::Debug,
	io::{self, ErrorKind},
};

use bitflags::bitflags;
use bytestruct::{Endian, ReadFromWithEndian, WriteToWithEndian, int_enum};
use bytestruct_derive::ByteStruct;

int_enum! {
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum IndexToLocFormat: i16 {
		Offset16 = 0x00,
		Offset32 = 0x01,
	}
}

int_enum! {
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum FontDirectionHint: i16 {
		Mixed = 0x00,
		LR = 0x01,
		LRWithNeutrals = 0x02,
		RL = 0x03,
		RLWithNeutals = 0x04,
	}
}

bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct MacStyle: u16 {
		const BOLD   = 0x01;
		const ITALIC    = 0x02;
		const UNDERLINE = 0x04;
		const OUTLINE    = 0x08;
		const SHADOW    = 0x10;
		const CONDENSED    = 0x20;
		const EXTENDED    = 0x40;
	}
}

impl WriteToWithEndian for MacStyle {
	fn write_to_with_endian<W: io::Write>(&self, writer: &mut W, endian: bytestruct::Endian) -> io::Result<()> {
		self.bits().write_to_with_endian(writer, endian)
	}
}

impl ReadFromWithEndian for MacStyle {
	fn read_from_with_endian<R: io::Read>(reader: &mut R, endian: bytestruct::Endian) -> io::Result<Self> {
		let bits = u16::read_from_with_endian(reader, endian)?;
		Ok(Self::from_bits_truncate(bits))
	}
}

bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct HeadTableFlags: u16 {
		/// The baseline is at y = 0.
		const BASELINE_AT_Y0 = 0x01;
		/// The left sidebearing point is at x = 0. Only matters to TrueType hinting.
		const LEFT_AT_X0 = 0x02;
		/// Hinting instructions may behave differently at different point sizes.
		const INSTRUCTIONS_DEPEND_ON_SIZE = 0x04;
		/// Round the pixels-per-em to a whole number in all scaler maths.
		const FORCE_INTEGER_PPEM = 0x08;
		/// Hinting instructions may change advance widths, so they might not scale linearly.
		const INSTRUCTIONS_ALTER_ADVANCE = 0x10;
		// Bits 5-10 are unused in OpenType (Apple uses some of them for AAT layout).
		/// The font was optimised or compressed (e.g. for WOFF2) without losing anything.
		const LOSSLESS = 0x0800;
		/// The font was converted from another format, and should produce compatible metrics.
		const CONVERTED = 0x1000;
		/// The font is optimised for ClearType subpixel rendering.
		const CLEARTYPE_OPTIMISED = 0x2000;
		/// This is a "last resort" font, whose glyphs stand in for whole Unicode ranges.
		const LAST_RESORT = 0x4000;
		// Bit 15 is reserved.
	}
}

impl WriteToWithEndian for HeadTableFlags {
	fn write_to_with_endian<W: io::Write>(&self, writer: &mut W, endian: bytestruct::Endian) -> io::Result<()> {
		self.bits().write_to_with_endian(writer, endian)
	}
}

impl ReadFromWithEndian for HeadTableFlags {
	fn read_from_with_endian<R: io::Read>(reader: &mut R, endian: bytestruct::Endian) -> io::Result<Self> {
		let bits = u16::read_from_with_endian(reader, endian)?;
		Ok(Self::from_bits_truncate(bits))
	}
}

#[derive(Debug, ByteStruct)]
pub(super) struct HeadTable {
	major: u16,
	minor: u16,
	revision: u32,
	checksum_adjustment: u32,
	magic_number: u32,
	flags: HeadTableFlags,
	pub(super) units_per_em: u16,
	created: u64,
	modified: u64,
	pub(super) x_min: i16,
	pub(super) y_min: i16,
	pub(super) x_max: i16,
	pub(super) y_max: i16,
	mac_style: MacStyle,
	lowest_rec_ppem: u16,
	font_hint_direction: FontDirectionHint,
	pub(super) index_to_loc_format: IndexToLocFormat,
	glyph_data_format: i16,
}

int_enum! {
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum MaxPTableVersion: i32 {
		Version05 = 0x00005000,
		Version1 = 0x00010000,
	}
}

pub(super) struct MaxPTable {
	version: MaxPTableVersion,
	pub(super) num_glyphs: u16,
	v1_extension: MaxPTableV1Extension,
}

impl WriteToWithEndian for MaxPTable {
	fn write_to_with_endian<W: io::Write>(&self, writer: &mut W, endian: bytestruct::Endian) -> io::Result<()> {
		self.version.write_to_with_endian(writer, endian)?;
		self.num_glyphs.write_to_with_endian(writer, endian)?;
		if self.version != MaxPTableVersion::Version05 {
			self.v1_extension.write_to_with_endian(writer, endian)?;
		}

		Ok(())
	}
}

impl ReadFromWithEndian for MaxPTable {
	fn read_from_with_endian<R: io::Read>(reader: &mut R, endian: bytestruct::Endian) -> io::Result<Self> {
		let version = MaxPTableVersion::read_from_with_endian(reader, endian)?;
		let num_glyphs = u16::read_from_with_endian(reader, endian)?;
		let v1_extension = if version != MaxPTableVersion::Version05 {
			MaxPTableV1Extension::read_from_with_endian(reader, endian)?
		} else {
			MaxPTableV1Extension::default()
		};

		Ok(Self {
			version,
			num_glyphs,
			v1_extension,
		})
	}
}

#[derive(Debug, ByteStruct, Default)]
pub(super) struct MaxPTableV1Extension {
	max_points: u16,
	max_contours: u16,
	max_composite_points: u16,
	max_composite_contours: u16,
	max_zones: u16,
	max_twilight_zone_points: u16,
	max_storage: u16,
	max_function_defs: u16,
	max_instruction_defs: u16,
	max_stack_elements: u16,
	max_instruction_size: u16,
	max_component_elements: u16,
	max_component_depth: u16,
}

#[derive(Debug, ByteStruct)]
pub(super) struct HorizontalHeaderTable {
	version: u32,
	pub(super) ascender: i16,
	pub(super) descender: i16,
	pub(super) line_gap: i16,
	max_advance_width: u16,
	min_left_side_bearing: i16,
	min_right_side_bearing: i16,
	max_extent: i16,
	caret_slope_rise: i16,
	caret_slope_run: i16,
	caret_offset: i16,
	_reserved: u64,
	metrics_data_format: i16,
	pub(super) num_hmetrics: u16,
}

#[derive(Debug, ByteStruct, Clone)]
pub(super) struct LongHorizontalMetric {
	pub(super) advance_width: u16,
	pub(super) left_side_bearing: i16,
}

pub(super) struct HorizontalMetricsTable {
	h_metrics: Vec<LongHorizontalMetric>,
	left_side_bearings: Vec<i16>,
}

impl HorizontalMetricsTable {
	pub(super) fn read_from<R: io::Read>(reader: &mut R, num_h_metrics: usize, num_glyphs: usize) -> io::Result<Self> {
		if num_glyphs < num_h_metrics {
			return Err(io::Error::new(
				ErrorKind::InvalidData,
				"num_glyphs must be >= num_h_metrics",
			));
		}

		let mut h_metrics = Vec::with_capacity(num_h_metrics);
		let mut left_side_bearings = Vec::with_capacity(num_glyphs - num_h_metrics);
		for _ in 0..num_h_metrics {
			h_metrics.push(LongHorizontalMetric::read_from_with_endian(reader, Endian::Big)?);
		}

		for _ in 0..(num_glyphs - num_h_metrics) {
			left_side_bearings.push(i16::read_from_with_endian(reader, Endian::Big)?);
		}

		Ok(Self {
			h_metrics,
			left_side_bearings,
		})
	}

	pub(super) fn lookup(&self, glyph_id: usize) -> LongHorizontalMetric {
		if glyph_id < self.h_metrics.len() {
			return self.h_metrics[glyph_id].clone();
		}

		LongHorizontalMetric {
			advance_width: self.h_metrics[self.h_metrics.len() - 1].advance_width,
			left_side_bearing: self.left_side_bearings[glyph_id - self.h_metrics.len()],
		}
	}
}
