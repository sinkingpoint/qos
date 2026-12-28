use std::{
	fmt::Debug,
	io::{self, Cursor, ErrorKind, Read},
};

use bitflags::bitflags;
use bytestruct::{Endian, ReadFromWithEndian, WriteToWithEndian};
use bytestruct_derive::ByteStruct;

use super::{Glyph, tables::IndexToLocFormat};

pub(super) struct LocaTable {
	pub(super) offsets: Vec<usize>,
}

impl LocaTable {
	pub(super) fn read_from<R: io::Read>(
		reader: &mut R,
		num_glyphs: usize,
		size: IndexToLocFormat,
		glyf_length: usize,
	) -> io::Result<Self> {
		let mut offsets = Vec::with_capacity(num_glyphs + 1);
		let mut last = None;
		for _ in 0..(num_glyphs + 1) {
			let offset = match size {
				IndexToLocFormat::Offset16 => (u16::read_from_with_endian(reader, Endian::Big)? as usize) * 2,
				IndexToLocFormat::Offset32 => u32::read_from_with_endian(reader, Endian::Big)? as usize,
			};
			if let Some(l) = last
				&& offset < l
			{
				return Err(io::Error::new(
					ErrorKind::InvalidData,
					"got invalid loca table that wasn't increasing",
				));
			}

			offsets.push(offset);
			last = Some(offset);
		}

		// The offsets never decrease, so if the last one is inside glyf, every glyph's range is.
		if let Some(&end) = offsets.last()
			&& end > glyf_length
		{
			return Err(io::Error::new(
				ErrorKind::InvalidData,
				format!("got invalid loca table that ends at {end}, past the end of glyf at {glyf_length}"),
			));
		}

		Ok(Self { offsets })
	}

	pub fn offset_for_glyph(&self, glyph_idx: usize) -> Option<(usize, usize)> {
		let start = self.offsets.get(glyph_idx).copied()?;
		let end = self.offsets.get(glyph_idx + 1).copied()?;

		Some((start, end))
	}
}

pub(super) struct GlyfTable {
	pub(super) raw_bytes: Vec<u8>,
}

impl ReadFromWithEndian for GlyfTable {
	fn read_from_with_endian<T: Read>(source: &mut T, _endian: Endian) -> io::Result<Self> {
		let mut raw_bytes = Vec::new();
		source.read_to_end(&mut raw_bytes)?;

		Ok(Self { raw_bytes })
	}
}

impl GlyfTable {
	pub fn glyf_at(&self, offset: usize, end: usize) -> io::Result<Glyph> {
		let mut cursor = Cursor::new(&self.raw_bytes[offset..end]);
		let header = GlyfHeader::read_from_with_endian(&mut cursor, Endian::Big)?;
		let num_contours = header.num_contours as usize;
		if header.num_contours < 0 {
			Ok(Glyph::Composite(header, CompositeGlyfEntry::read(&mut cursor)?))
		} else {
			Ok(Glyph::Normal(header, GlyfEntry::read(&mut cursor, num_contours)?))
		}
	}
}

#[derive(Debug, Clone, ByteStruct)]
pub(super) struct GlyfHeader {
	pub(super) num_contours: i16,
	pub(super) x_min: i16,
	pub(super) y_min: i16,
	pub(super) x_max: i16,
	pub(super) y_max: i16,
}

bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct GlyfFlags: u8 {
		const ON_CURVE_POINT = 0x1;
		const X_SHORT_VECTOR = 0x2;
		const Y_SHORT_VECTOR = 0x4;
		const REPEAT_FLAG = 0x8;
		const X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR = 0x10;
		const Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR = 0x20;
		const OVERLAP_SIMPLE = 0x40;
	}
}

impl WriteToWithEndian for GlyfFlags {
	fn write_to_with_endian<W: io::Write>(&self, writer: &mut W, endian: bytestruct::Endian) -> io::Result<()> {
		self.bits().write_to_with_endian(writer, endian)
	}
}

impl ReadFromWithEndian for GlyfFlags {
	fn read_from_with_endian<R: io::Read>(reader: &mut R, endian: bytestruct::Endian) -> io::Result<Self> {
		let bits = u8::read_from_with_endian(reader, endian)?;
		Ok(Self::from_bits_truncate(bits))
	}
}

/// The point halfway between two points, worked out in i32 so points far apart can't overflow.
pub(super) fn midpoint((x1, y1): (i16, i16), (x2, y2): (i16, i16)) -> (i16, i16) {
	(
		((x1 as i32 + x2 as i32) / 2) as i16,
		((y1 as i32 + y2 as i32) / 2) as i16,
	)
}

#[derive(Debug, Clone)]
pub(super) enum ContourSegment {
	Line {
		x1: i16,
		y1: i16,
		x2: i16,
		y2: i16,
	},
	Curve {
		x1: i16,
		y1: i16,
		cx: i16,
		cy: i16,
		x2: i16,
		y2: i16,
	},
}

#[derive(Debug, Clone)]
pub(super) struct GlyfEntry {
	pub(super) end_pts_of_contour: Vec<u16>,
	pub(super) instructions: Vec<u8>,
	pub(super) flags: Vec<GlyfFlags>,
	pub(super) x_points: Vec<i16>,
	pub(super) y_points: Vec<i16>,
	pub(super) contours: Vec<Vec<ContourSegment>>,
}

impl GlyfEntry {
	pub(super) fn read<T: Read>(reader: &mut T, num_contours: usize) -> io::Result<Self> {
		let mut end_pts_of_contour = Vec::with_capacity(num_contours);
		let mut last = None;
		for _ in 0..num_contours {
			let next = u16::read_from_with_endian(reader, Endian::Big)?;
			if let Some(l) = last
				&& next <= l
			{
				return Err(io::Error::new(
					ErrorKind::InvalidData,
					"found bad contour point that wasn't increasing",
				));
			}
			end_pts_of_contour.push(next);
			last = Some(next);
		}

		let instructions_length = u16::read_from_with_endian(reader, Endian::Big)?;
		let mut instructions = vec![0_u8; instructions_length as usize];
		reader.read_exact(&mut instructions)?;

		let num_points = end_pts_of_contour.last().map(|e| (*e as usize) + 1).unwrap_or(0);
		let mut flags = Vec::with_capacity(num_points);
		while flags.len() < num_points {
			let flag = GlyfFlags::read_from_with_endian(reader, Endian::Big)?;
			flags.push(flag);

			if !flag.contains(GlyfFlags::REPEAT_FLAG) {
				continue;
			}

			let num_repeats = u8::read_from_with_endian(reader, Endian::Big)?;
			for _ in 0..num_repeats {
				flags.push(flag);
				if flags.len() > num_points {
					return Err(io::Error::new(ErrorKind::InvalidData, "got too many points"));
				}
			}
		}

		let mut decode_pts = |short_flag: GlyfFlags, same_or_positive_flag: GlyfFlags| -> io::Result<Vec<i16>> {
			let mut points = Vec::with_capacity(num_points);
			let mut last: i16 = 0;
			while points.len() < num_points {
				let next_flag = flags[points.len()];
				let delta = if next_flag.contains(short_flag) {
					if next_flag.contains(same_or_positive_flag) {
						u8::read_from_with_endian(reader, Endian::Big)? as i16
					} else {
						-(u8::read_from_with_endian(reader, Endian::Big)? as i16)
					}
				} else {
					if next_flag.contains(same_or_positive_flag) {
						0
					} else {
						i16::read_from_with_endian(reader, Endian::Big)?
					}
				};

				last = last
					.checked_add(delta)
					.ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "point went out of bounds"))?;
				points.push(last);
			}

			Ok(points)
		};

		let x_points = decode_pts(
			GlyfFlags::X_SHORT_VECTOR,
			GlyfFlags::X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR,
		)?;

		let y_points = decode_pts(
			GlyfFlags::Y_SHORT_VECTOR,
			GlyfFlags::Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR,
		)?;

		let mut contours = Vec::new();
		for (i, end_point) in end_pts_of_contour.iter().map(|p| *p as usize).enumerate() {
			let mut segments = Vec::new();
			let start_point = if i == 0 {
				0
			} else {
				end_pts_of_contour[i - 1] as usize + 1
			};
			let contour_x_points = &x_points[start_point..=end_point];
			let contour_y_points = &y_points[start_point..=end_point];
			let contour_flags = &flags[start_point..=end_point];
			let point = |index: usize| (contour_x_points[index], contour_y_points[index]);
			let last_point = contour_x_points.len() - 1;

			// The contour starts on its first on-curve point, and walks every point after it, wrapping around to
			// the one before it. If every point is off the curve there's no real point to start on, so it starts
			// on the implied on-curve point between the last point and the first, and walks all of them.
			let (start, walk) = match contour_flags.iter().position(|f| f.contains(GlyfFlags::ON_CURVE_POINT)) {
				Some(first_on_curve_point) => (
					point(first_on_curve_point),
					((first_on_curve_point + 1)..contour_x_points.len()).chain(0..first_on_curve_point),
				),
				None => (
					midpoint(point(last_point), point(0)),
					(0..contour_x_points.len()).chain(0..0),
				),
			};

			let mut current_position = start;
			let mut waiting_control_point = None;
			for index in walk {
				let flags = contour_flags[index];
				if let Some((cx, cy)) = waiting_control_point {
					if flags.contains(GlyfFlags::ON_CURVE_POINT) {
						segments.push(ContourSegment::Curve {
							x1: current_position.0,
							y1: current_position.1,
							cx,
							cy,
							x2: contour_x_points[index],
							y2: contour_y_points[index],
						});
						current_position = (contour_x_points[index], contour_y_points[index]);
						waiting_control_point = None;
					} else {
						let (mx, my) = midpoint((cx, cy), point(index));

						segments.push(ContourSegment::Curve {
							x1: current_position.0,
							y1: current_position.1,
							cx,
							cy,
							x2: mx,
							y2: my,
						});

						current_position = (mx, my);
						waiting_control_point = Some((contour_x_points[index], contour_y_points[index]));
					}
				} else {
					if flags.contains(GlyfFlags::ON_CURVE_POINT) {
						segments.push(ContourSegment::Line {
							x1: current_position.0,
							y1: current_position.1,
							x2: contour_x_points[index],
							y2: contour_y_points[index],
						});
						current_position = (contour_x_points[index], contour_y_points[index]);
					} else {
						waiting_control_point = Some((contour_x_points[index], contour_y_points[index]));
					}
				}
			}

			// Close the contour back to where it started, treating the start as one last on-curve point.
			if let Some((cx, cy)) = waiting_control_point {
				segments.push(ContourSegment::Curve {
					x1: current_position.0,
					y1: current_position.1,
					cx,
					cy,
					x2: start.0,
					y2: start.1,
				});
			} else if current_position != start {
				segments.push(ContourSegment::Line {
					x1: current_position.0,
					y1: current_position.1,
					x2: start.0,
					y2: start.1,
				});
			}

			contours.push(segments);
		}

		Ok(Self {
			end_pts_of_contour,
			instructions,
			flags,
			x_points,
			y_points,
			contours,
		})
	}
}

bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct CompositeGlyfFlags: u16 {
		/// The two arguments are 16 bits each, rather than 8.
		const ARG_1_AND_2_ARE_WORDS = 0x0001;
		/// The arguments are an x and y offset. If clear, they're point numbers to line up instead.
		const ARGS_ARE_XY_VALUES = 0x0002;
		/// Round the x and y offset to the pixel grid. Only matters for hinting.
		const ROUND_XY_TO_GRID = 0x0004;
		/// One F2Dot14 scale for both x and y follows the arguments.
		const WE_HAVE_A_SCALE = 0x0008;
		/// Another component follows this one.
		const MORE_COMPONENTS = 0x0020;
		/// Separate F2Dot14 x and y scales follow the arguments.
		const WE_HAVE_AN_X_AND_Y_SCALE = 0x0040;
		/// A 2x2 F2Dot14 matrix follows the arguments.
		const WE_HAVE_A_TWO_BY_TWO = 0x0080;
		/// Hinting instructions follow the last component.
		const WE_HAVE_INSTRUCTIONS = 0x0100;
		/// Use this component's advance width and side bearing for the whole composite.
		const USE_MY_METRICS = 0x0200;
		/// This component's outline overlaps the other components'.
		const OVERLAP_COMPOUND = 0x0400;
		/// Scale the offset along with the component, the way Apple does it.
		const SCALED_COMPONENT_OFFSET = 0x0800;
		/// Don't scale the offset, the way Microsoft does it.
		const UNSCALED_COMPONENT_OFFSET = 0x1000;
	}
}

impl WriteToWithEndian for CompositeGlyfFlags {
	fn write_to_with_endian<W: io::Write>(&self, writer: &mut W, endian: bytestruct::Endian) -> io::Result<()> {
		self.bits().write_to_with_endian(writer, endian)
	}
}

impl ReadFromWithEndian for CompositeGlyfFlags {
	fn read_from_with_endian<R: io::Read>(reader: &mut R, endian: bytestruct::Endian) -> io::Result<Self> {
		let bits = u16::read_from_with_endian(reader, endian)?;
		Ok(Self::from_bits_truncate(bits))
	}
}

#[derive(Debug, Clone)]
pub(super) enum GlyfEntryArg {
	Offset(i16),
	Point(u16),
}

#[derive(Debug, Clone)]
pub(super) enum GlyfEntryTransform {
	None,
	Scale(i16),
	XYScale(i16, i16),
	Matrix(i16, i16, i16, i16),
}

#[derive(Debug, Clone)]
pub(super) struct CompositeGlyfComponent {
	flags: CompositeGlyfFlags,
	glyph_idx: u16,
	arg1: GlyfEntryArg,
	arg2: GlyfEntryArg,
	transform: GlyfEntryTransform,
}

#[derive(Debug, Clone)]
pub(super) struct CompositeGlyfEntry {
	components: Vec<CompositeGlyfComponent>,
}

impl CompositeGlyfEntry {
	fn read<T: Read>(reader: &mut T) -> io::Result<Self> {
		let mut components = Vec::new();
		loop {
			let flags = CompositeGlyfFlags::read_from_with_endian(reader, Endian::Big)?;
			let glyph_idx = u16::read_from_with_endian(reader, Endian::Big)?;
			let (arg1, arg2) = if flags.contains(CompositeGlyfFlags::ARG_1_AND_2_ARE_WORDS) {
				if flags.contains(CompositeGlyfFlags::ARGS_ARE_XY_VALUES) {
					(
						GlyfEntryArg::Offset(i16::read_from_with_endian(reader, Endian::Big)?),
						GlyfEntryArg::Offset(i16::read_from_with_endian(reader, Endian::Big)?),
					)
				} else {
					(
						GlyfEntryArg::Point(u16::read_from_with_endian(reader, Endian::Big)?),
						GlyfEntryArg::Point(u16::read_from_with_endian(reader, Endian::Big)?),
					)
				}
			} else {
				if flags.contains(CompositeGlyfFlags::ARGS_ARE_XY_VALUES) {
					(
						GlyfEntryArg::Offset(i8::read_from_with_endian(reader, Endian::Big)? as i16),
						GlyfEntryArg::Offset(i8::read_from_with_endian(reader, Endian::Big)? as i16),
					)
				} else {
					(
						GlyfEntryArg::Point(u8::read_from_with_endian(reader, Endian::Big)? as u16),
						GlyfEntryArg::Point(u8::read_from_with_endian(reader, Endian::Big)? as u16),
					)
				}
			};

			let transform = if flags.contains(CompositeGlyfFlags::WE_HAVE_A_SCALE) {
				GlyfEntryTransform::Scale(i16::read_from_with_endian(reader, Endian::Big)?)
			} else if flags.contains(CompositeGlyfFlags::WE_HAVE_AN_X_AND_Y_SCALE) {
				GlyfEntryTransform::XYScale(
					i16::read_from_with_endian(reader, Endian::Big)?,
					i16::read_from_with_endian(reader, Endian::Big)?,
				)
			} else if flags.contains(CompositeGlyfFlags::WE_HAVE_A_TWO_BY_TWO) {
				GlyfEntryTransform::Matrix(
					i16::read_from_with_endian(reader, Endian::Big)?,
					i16::read_from_with_endian(reader, Endian::Big)?,
					i16::read_from_with_endian(reader, Endian::Big)?,
					i16::read_from_with_endian(reader, Endian::Big)?,
				)
			} else {
				GlyfEntryTransform::None
			};

			components.push(CompositeGlyfComponent {
				flags,
				glyph_idx,
				arg1,
				arg2,
				transform,
			});

			if !flags.contains(CompositeGlyfFlags::MORE_COMPONENTS) {
				break;
			}
		}
		Ok(CompositeGlyfEntry { components })
	}
}
