use std::{
	cell::RefCell,
	collections::HashMap,
	fmt::Debug,
	fs::File,
	io::{self, Cursor, Read},
	path::Path,
	rc::Rc,
};

use bytestruct::{Endian, ReadFrom, ReadFromWithEndian};
use bytestruct_derive::ByteStruct;

mod cmap;
mod glyf;
mod tables;

use cmap::CMapTable;
use glyf::{CompositeGlyfEntry, GlyfEntry, GlyfTable, LocaTable};
use tables::{HeadTable, HorizontalHeaderTable, HorizontalMetricsTable, MaxPTable};

use crate::font::{
	Font,
	opentype::glyf::{ContourSegment, GlyfHeader},
	raster::raster,
};

const TRUE_TYPE_FONT_VERSION: u32 = 0x00010000;

pub struct OpenTypeFont {
	header: OpenTypeFontHeader,
	data: Vec<u8>,

	head_table: HeadTable,
	maxp_table: MaxPTable,
	hhea_table: HorizontalHeaderTable,
	hmtx_table: HorizontalMetricsTable,
	cmap_table: CMapTable,
	loca_table: LocaTable,
	glyf_table: GlyfTable,
}

impl OpenTypeFont {
	/// Loads and parses a font file. It comes back in an `Rc` so any number of `SizedOpenTypeFont`s can share it.
	pub fn from_file<P: AsRef<Path>>(p: P) -> io::Result<Rc<Self>> {
		let mut file = File::open(p)?;
		let mut data = Vec::new();
		file.read_to_end(&mut data)?;
		let header = OpenTypeFontHeader::read_from(&mut Cursor::new(&data))?;
		let head_table =
			HeadTable::read_from_with_endian(&mut Cursor::new(header.get_raw_table("head", &data)?), Endian::Big)?;
		let maxp_table =
			MaxPTable::read_from_with_endian(&mut Cursor::new(header.get_raw_table("maxp", &data)?), Endian::Big)?;
		let hhea_table = HorizontalHeaderTable::read_from_with_endian(
			&mut Cursor::new(header.get_raw_table("hhea", &data)?),
			Endian::Big,
		)?;
		let hmtx_table = HorizontalMetricsTable::read_from(
			&mut Cursor::new(header.get_raw_table("hmtx", &data)?),
			hhea_table.num_hmetrics as usize,
			maxp_table.num_glyphs as usize,
		)?;
		let cmap_table =
			CMapTable::read_from_with_endian(&mut Cursor::new(header.get_raw_table("cmap", &data)?), Endian::Big)?;
		let glyf_table =
			GlyfTable::read_from_with_endian(&mut Cursor::new(header.get_raw_table("glyf", &data)?), Endian::Big)?;
		let loca_table = LocaTable::read_from(
			&mut Cursor::new(header.get_raw_table("loca", &data)?),
			maxp_table.num_glyphs as usize,
			head_table.index_to_loc_format,
			glyf_table.raw_bytes.len(),
		)?;
		Ok(Rc::new(Self {
			header,
			data,
			head_table,
			maxp_table,
			hhea_table,
			hmtx_table,
			cmap_table,
			loca_table,
			glyf_table,
		}))
	}

	fn glyph_index(&self, c: char) -> Option<usize> {
		self.cmap_table.char_to_glyph_index(c)
	}

	fn char_to_glyph(&self, c: char) -> Option<Glyph> {
		let glyph_idx = self.glyph_index(c)?;
		let (offset, end) = self.loca_table.offset_for_glyph(glyph_idx)?;
		if offset == end {
			return Some(Glyph::Empty);
		}
		self.glyf_table.glyf_at(offset, end).ok()
	}
}

/// An OpenType font at a fixed pixel size, ready to draw with. Several sizes can share one loaded font.
pub struct SizedOpenTypeFont {
	size: usize,
	font: Rc<OpenTypeFont>,
	scale: f64,

	glyph_cache: RefCell<HashMap<char, Option<Glyph>>>,
}

impl Font for SizedOpenTypeFont {
	fn glyph_size(&self, c: char) -> (i32, i32) {
		if let Some(glyph) = self.get_glyph(c) {
			self.to_px(glyph.size())
		} else {
			(0, 0)
		}
	}

	fn draw_glyph(&self, canvas: &mut crate::Canvas, x: i32, y: i32, c: char, color: crate::Color) {
		if let Some(glyph) = self.get_glyph(c) {
			match glyph {
				Glyph::Empty | Glyph::Composite(_, _) => (),
				Glyph::Normal(header, glyph) => {
					let mut lines = Vec::new();
					for contour in glyph.contours.iter() {
						for segment in contour.iter() {
							let mut segment_lines =
								contour_segment_to_lines(segment, self.scale, header.x_min as f64, header.y_max as f64);

							lines.append(&mut segment_lines);
						}
					}

					// One spare pixel each way, in case rounding puts an edge just past the glyph's box.
					let (width, height) = self.to_px((
						header.x_max as i32 - header.x_min as i32,
						header.y_max as i32 - header.y_min as i32,
					));
					let raster = raster(width as usize + 1, height as usize + 1, lines);

					// x is the pen position and y is the baseline. The glyph's ink starts x_min to the right of the
					// pen, and its top is y_max above the baseline.
					let left = x + (header.x_min as f64 * self.scale).round() as i32;
					let top = y - (header.y_max as f64 * self.scale).round() as i32;
					for (dy, row) in raster.iter().enumerate() {
						for (dx, &coverage) in row.iter().enumerate() {
							if coverage == 0. {
								continue;
							}

							let (px, py) = (left + dx as i32, top + dy as i32);
							let Some(existing_col) = canvas.pixel_at(px, py) else {
								continue;
							};

							let combined = color.mix(existing_col, coverage);
							canvas.set_pixel(px, py, combined);
						}
					}
				}
			}
		}
	}

	fn advance(&self, ch: char) -> i32 {
		if let Some(glyph_id) = self.font.glyph_index(ch) {
			let advance = self.font.hmtx_table.lookup(glyph_id);
			return (advance.advance_width as f64 * self.scale).round() as i32;
		}

		0
	}

	fn line_height(&self) -> i32 {
		// Built from the rounded ascent and descent, so the baseline sits ascent() down and there's always room
		// for the descent below it.
		self.ascent() + self.descent() + (self.font.hhea_table.line_gap as f64 * self.scale).round() as i32
	}

	fn ascent(&self) -> i32 {
		(self.font.hhea_table.ascender as f64 * self.scale).round() as i32
	}
}

impl SizedOpenTypeFont {
	/// Pixels from the baseline to the bottom of a line. The descender is negative, since it's below the baseline.
	/// Rounded up so descenders always fit.
	fn descent(&self) -> i32 {
		(-(self.font.hhea_table.descender as f64) * self.scale).ceil() as i32
	}

	/// Creates a font that draws `font` at `size` pixels per em.
	pub fn new(font: Rc<OpenTypeFont>, size: usize) -> Self {
		let scale = size as f64 / font.head_table.units_per_em as f64;
		Self {
			size,
			font,
			scale,
			glyph_cache: RefCell::new(HashMap::new()),
		}
	}

	fn get_glyph(&self, c: char) -> Option<Glyph> {
		if let Some(g) = self.glyph_cache.borrow().get(&c) {
			return g.to_owned();
		}

		let glyph = self.font.char_to_glyph(c);
		self.glyph_cache.borrow_mut().insert(c, glyph.clone());
		glyph
	}

	fn to_px(&self, point: (i32, i32)) -> (i32, i32) {
		(
			(self.scale * point.0 as f64).ceil() as i32,
			(self.scale * point.1 as f64).ceil() as i32,
		)
	}
}

#[derive(Debug, Clone)]
enum Glyph {
	Empty,
	Normal(GlyfHeader, GlyfEntry),
	Composite(GlyfHeader, CompositeGlyfEntry),
}

impl Glyph {
	fn size(&self) -> (i32, i32) {
		match self {
			Self::Empty => (0, 0),
			Self::Normal(h, _) => (h.x_max as i32 - h.x_min as i32, h.y_max as i32 - h.y_min as i32),
			Self::Composite(h, _) => (h.x_max as i32 - h.x_min as i32, h.y_max as i32 - h.y_min as i32),
		}
	}
}

struct OpenTypeFontHeader {
	version: u32,
	search_range: u16,
	entry_selector: u16,
	range_shift: u16,
	table_records: Vec<TableRecord>,
}

impl OpenTypeFontHeader {
	fn get_raw_table<'a>(&self, tag: &str, data: &'a [u8]) -> io::Result<&'a [u8]> {
		for table in self.table_records.iter() {
			if table.tag == tag {
				let (offset, length) = (table.offset as usize, table.length as usize);
				if data.len() < length || data.len() - length < offset {
					return Err(io::Error::new(
						io::ErrorKind::InvalidData,
						format!(
							"table {} would read past the length of the font with length {} at offset {}",
							tag, table.length, table.offset
						),
					));
				}

				return Ok(&data[offset..offset + length]);
			}
		}

		Err(io::Error::other(format!("table {} not found", tag)))
	}
}

impl ReadFrom for OpenTypeFontHeader {
	fn read_from<T: Read>(source: &mut T) -> io::Result<Self> {
		let version = u32::read_from_with_endian(source, bytestruct::Endian::Big)?;
		if version != TRUE_TYPE_FONT_VERSION {
			return Err(io::Error::other("invalid TTF version"));
		}

		let num_tables = u16::read_from_with_endian(source, bytestruct::Endian::Big)?;
		let search_range = u16::read_from_with_endian(source, bytestruct::Endian::Big)?;
		let entry_selector = u16::read_from_with_endian(source, bytestruct::Endian::Big)?;
		let range_shift = u16::read_from_with_endian(source, bytestruct::Endian::Big)?;

		let mut table_records = Vec::with_capacity(num_tables as usize);
		for _ in 0..num_tables {
			table_records.push(TableRecord::read_from(source)?);
		}

		Ok(Self {
			version,
			search_range,
			entry_selector,
			range_shift,
			table_records,
		})
	}
}

#[derive(ByteStruct)]
struct TableRecordTag([u8; 4]);

impl Debug for TableRecordTag {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_fmt(format_args!(
			"TableRecordTag({}{}{}{})",
			self.0[0] as char, self.0[1] as char, self.0[2] as char, self.0[3] as char
		))
	}
}

impl PartialEq<str> for TableRecordTag {
	fn eq(&self, other: &str) -> bool {
		let other_bytes = other.as_bytes();
		other_bytes.len() <= 4
			&& self.0[..other_bytes.len()] == *other_bytes
			&& self.0[other_bytes.len()..].iter().all(|b| *b == b' ')
	}
}

impl PartialEq<&str> for TableRecordTag {
	fn eq(&self, other: &&str) -> bool {
		self == *other
	}
}

#[derive(Debug, ByteStruct)]
#[big_endian]
struct TableRecord {
	tag: TableRecordTag,
	checksum: u32,
	offset: u32,
	length: u32,
}

fn contour_segment_to_lines(cs: &ContourSegment, scale: f64, x_min: f64, y_max: f64) -> Vec<(f64, f64, f64, f64)> {
	// Move the glyph's left edge to x = 0, and flip y so the glyph's top is at y = 0 and y goes down, then
	// scale from font units to pixels.
	let transform_x = |x: f64| (x - x_min) * scale;
	let transform_y = |y: f64| (y_max - y) * scale;
	match *cs {
		ContourSegment::Line { x1, y1, x2, y2 } => vec![(
			transform_x(x1 as f64),
			transform_y(y1 as f64),
			transform_x(x2 as f64),
			transform_y(y2 as f64),
		)],
		ContourSegment::Curve { x1, y1, cx, cy, x2, y2 } => {
			let point = |t: f64| {
				// point = (1 − t)² × P0 + 2 × (1 − t) × t × C + t² × P1
				let x = (1. - t).powi(2) * x1 as f64 + 2. * (1. - t) * t * cx as f64 + t.powi(2) * x2 as f64;
				let y = (1. - t).powi(2) * y1 as f64 + 2. * (1. - t) * t * cy as f64 + t.powi(2) * y2 as f64;

				(x, y)
			};

			let mut points = Vec::new();
			let mut current_point = (x1 as f64, y1 as f64);
			let increment = 1. / 8.;
			for i in 1..=8 {
				let next_point = point(i as f64 * increment);
				points.push((
					transform_x(current_point.0),
					transform_y(current_point.1),
					transform_x(next_point.0),
					transform_y(next_point.1),
				));

				current_point = (next_point.0, next_point.1);
			}

			points
		}
	}
}

#[cfg(test)]
mod test {
	use std::io::Cursor;

	use bytestruct::{Endian, ReadFromWithEndian};

	use crate::font::opentype::{
		OpenTypeFont,
		glyf::{GlyfEntry, GlyfHeader},
	};

	#[test]
	fn test_load_font() {
		let font_file = OpenTypeFont::from_file("../configs/fonts/DejaVuSansMono.ttf").unwrap();
		assert_eq!(font_file.hmtx_table.lookup(0).advance_width, 1233);
		assert_eq!(font_file.hmtx_table.lookup(0).left_side_bearing, 104);

		// Glyphs past numberOfHMetrics (4 in this font) share the last advance and only store a side bearing.
		for (glyph_id, left_side_bearing) in [(4, 516), (3000, 346), (3376, 193)] {
			let metric = font_file.hmtx_table.lookup(glyph_id);
			assert_eq!(metric.advance_width, 1233, "advance of glyph {glyph_id}");
			assert_eq!(
				metric.left_side_bearing, left_side_bearing,
				"side bearing of glyph {glyph_id}"
			);
		}
	}

	#[test]
	fn test_cmap_lookup() {
		let font_file = OpenTypeFont::from_file("../configs/fonts/DejaVuSansMono.ttf").unwrap();
		for (c, glyph_id) in [
			// Printable ASCII is one segment with a delta of -29.
			('a', 68),
			// Another delta segment, far from ASCII.
			('€', 1916),
			// A segment whose glyphs are listed in glyph_id_array instead of using a delta.
			('Ǵ', 424),
			('ǵ', 425),
			// A control character, which falls in the gap between the first two segments.
			('\u{7}', 0),
			// Past the BMP, so a format 4 subtable can't contain it.
			('😀', 0),
		] {
			assert_eq!(
				font_file.cmap_table.char_to_glyph_index(c),
				Some(glyph_id),
				"glyph for {c:?}"
			);
		}

		// Through to the metrics: every glyph in a monospace font has the same advance.
		let a = font_file.cmap_table.char_to_glyph_index('a').unwrap();
		assert_eq!(font_file.hmtx_table.lookup(a).advance_width, 1233);
	}

	#[test]
	fn test_simple_glyph() {
		let font_file = OpenTypeFont::from_file("../configs/fonts/DejaVuSansMono.ttf").unwrap();
		let glyf = font_file.header.get_raw_table("glyf", &font_file.data).unwrap();

		let glyph_id = font_file.cmap_table.char_to_glyph_index('a').unwrap();
		let start = font_file.loca_table.offsets[glyph_id];
		let end = font_file.loca_table.offsets[glyph_id + 1];
		let mut reader = Cursor::new(&glyf[start..end]);

		let header = GlyfHeader::read_from_with_endian(&mut reader, Endian::Big).unwrap();
		assert_eq!(header.num_contours, 2);
		assert_eq!(
			(header.x_min, header.y_min, header.x_max, header.y_max),
			(133, -29, 1059, 1147)
		);

		let glyph = GlyfEntry::read(&mut reader, header.num_contours as usize).unwrap();
		// The outside of the 'a', then the hole in its bowl.
		assert_eq!(glyph.end_pts_of_contour, [11, 41]);
		assert_eq!(glyph.flags.len(), 42);
		assert_eq!(glyph.x_points.len(), 42);
		assert_eq!(glyph.y_points.len(), 42);
		assert_eq!((glyph.x_points[0], glyph.y_points[0]), (702, 563));

		// Every step is relative to the one before, so one bad step would throw the rest off and miss the
		// bounding box.
		assert_eq!(glyph.x_points.iter().min(), Some(&header.x_min));
		assert_eq!(glyph.x_points.iter().max(), Some(&header.x_max));
		assert_eq!(glyph.y_points.iter().min(), Some(&header.y_min));
		assert_eq!(glyph.y_points.iter().max(), Some(&header.y_max));
	}
}
