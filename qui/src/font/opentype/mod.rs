use std::{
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

use crate::font::opentype::glyf::GlyfHeader;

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
