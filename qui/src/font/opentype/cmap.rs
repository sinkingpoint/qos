use std::{
	fmt::Debug,
	io::{self, Cursor, ErrorKind, Read},
};

use bytestruct::{Endian, ReadFromWithEndian};
use bytestruct_derive::ByteStruct;

pub(super) struct CMapTable {
	version: u16,
	encoding_records: Vec<EncodingRecord>,
	subtables: Vec<Option<CMapSubTable>>,
	preferred_idx: usize,
}

impl CMapTable {
	pub fn char_to_glyph_index(&self, c: char) -> Option<usize> {
		let subtable = self.subtables[self.preferred_idx].as_ref().unwrap();
		subtable.char_to_glyph_index(c)
	}
}

impl ReadFromWithEndian for CMapTable {
	fn read_from_with_endian<T: Read>(source: &mut T, endian: Endian) -> io::Result<Self> {
		let mut all = Vec::new();
		source.read_to_end(&mut all)?;
		let mut source = Cursor::new(&all);
		let version = u16::read_from_with_endian(&mut source, endian)?;
		let num_encoding_records = u16::read_from_with_endian(&mut source, endian)?;
		let mut encoding_records = Vec::with_capacity(num_encoding_records as usize);
		for _ in 0..num_encoding_records {
			encoding_records.push(EncodingRecord::read_from_with_endian(&mut source, endian)?);
		}

		let mut subtables = vec![None; encoding_records.len()];
		for i in 0..encoding_records.len() {
			if encoding_records[i].offset as usize >= all.len() {
				continue;
			}

			let mut cursor = Cursor::new(&all[(encoding_records[i].offset as usize)..]);
			let format = u16::read_from_with_endian(&mut cursor, endian)?;
			subtables[i] = match format {
				0 => Some(CMapSubTable::Format0(CMapSubtableFormat0::read_from_with_endian(
					&mut cursor,
					endian,
				)?)),
				4 => Some(CMapSubTable::Format4(CMapSubtableFormat4::read_from_with_endian(
					&mut cursor,
					endian,
				)?)),
				_ => None, // Unsupported
			};
		}
		let preferred = [(3, 10), (0, 4), (3, 1), (0, 3), (0, 0), (0, 1), (0, 2)];
		let Some(preferred_idx) = encoding_records
			.iter()
			.enumerate()
			.filter(|(i, e)| subtables[*i].is_some() && preferred.contains(&(e.platform_id, e.encoding_id)))
			.min_by_key(|(_, e)| preferred.iter().position(|p| p == &(e.platform_id, e.encoding_id)))
			.map(|(i, _)| i)
		else {
			// We don't have any subtables that we support.
			return Err(io::Error::new(
				ErrorKind::InvalidData,
				"unsupported font - no supported cname subtables",
			));
		};

		Ok(Self {
			version,
			encoding_records,
			subtables,
			preferred_idx,
		})
	}
}

#[derive(Debug, ByteStruct)]
pub(super) struct EncodingRecord {
	platform_id: u16,
	encoding_id: u16,
	offset: u32,
}

#[derive(Debug, Clone)]
pub(super) enum CMapSubTable {
	Format0(CMapSubtableFormat0),
	Format4(CMapSubtableFormat4),
}

impl CMapSubTable {
	fn char_to_glyph_index(&self, c: char) -> Option<usize> {
		match self {
			Self::Format0(f) => f.char_to_glyph_index(c),
			Self::Format4(f) => f.char_to_glyph_index(c),
		}
	}
}

#[derive(Debug, Clone, ByteStruct)]
pub(super) struct CMapSubtableFormat0 {
	length: u16,
	language: u16,
	glyph_id_array: [u8; 256],
}

impl CMapSubtable for CMapSubtableFormat0 {
	const FORMAT: u16 = 0;
	fn char_to_glyph_index(&self, c: char) -> Option<usize> {
		let byte = u8::try_from(c).ok()?;
		self.glyph_id_array.get(byte as usize).map(|c| *c as usize)
	}
}

#[derive(Debug, Clone)]
pub(super) struct CMapSubtableFormat4 {
	language: u16,
	end_code: Vec<u16>,
	start_code: Vec<u16>,
	id_delta: Vec<i16>,
	id_range_offset: Vec<u16>,
	glyph_id_array: Vec<u16>,
}

impl ReadFromWithEndian for CMapSubtableFormat4 {
	fn read_from_with_endian<T: Read>(source: &mut T, endian: Endian) -> io::Result<Self> {
		let length = u16::read_from_with_endian(source, endian)? as usize;
		let language = u16::read_from_with_endian(source, endian)?;
		let seg_count = u16::read_from_with_endian(source, endian)?;
		if seg_count & 0x1 != 0 || seg_count == 0 {
			// seg_count is odd, which is strange for a multiple of two.
			return Err(io::Error::new(
				ErrorKind::InvalidData,
				format!("found odd seg_count*2: {}", seg_count),
			));
		}

		let seg_count = (seg_count / 2) as usize;
		let _search_range = u16::read_from_with_endian(source, endian)?;
		let _entry_selector = u16::read_from_with_endian(source, endian)?;
		let _range_shift = u16::read_from_with_endian(source, endian)?;
		let mut end_code = Vec::with_capacity(seg_count);
		for _ in 0..seg_count {
			end_code.push(u16::read_from_with_endian(source, endian)?);
		}

		let _pad = u16::read_from_with_endian(source, endian)?;

		let mut start_code = Vec::with_capacity(seg_count);
		for _ in 0..seg_count {
			start_code.push(u16::read_from_with_endian(source, endian)?);
		}

		let mut id_delta = Vec::with_capacity(seg_count);
		for _ in 0..seg_count {
			id_delta.push(i16::read_from_with_endian(source, endian)?);
		}

		let mut id_range_offset = Vec::with_capacity(seg_count);
		for _ in 0..seg_count {
			id_range_offset.push(u16::read_from_with_endian(source, endian)?);
		}

		let glyph_id_array_len = length
			.checked_sub(seg_count * 2 * 4 + 16)
			.ok_or(io::Error::new(ErrorKind::InvalidData, "invalid length"))?
			/ 2;
		let mut glyph_id_array = Vec::with_capacity(glyph_id_array_len);
		for _ in 0..glyph_id_array_len {
			glyph_id_array.push(u16::read_from_with_endian(source, endian)?);
		}

		Ok(Self {
			language,
			end_code,
			start_code,
			id_delta,
			id_range_offset,
			glyph_id_array,
		})
	}
}

impl CMapSubtable for CMapSubtableFormat4 {
	const FORMAT: u16 = 4;
	fn char_to_glyph_index(&self, c: char) -> Option<usize> {
		let Ok(code) = u16::try_from(c) else {
			return Some(0);
		};

		let segment_id = self.end_code.partition_point(|&end| end < code);
		let Some(&start_code) = self.start_code.get(segment_id) else {
			// Only possible if the table doesn't end with a 0xFFFF segment.
			return Some(0);
		};
		if start_code > code {
			// The character falls in a gap between segments.
			return Some(0);
		}

		// The delta is applied mod 65536, so do the sum in u16 with the delta's bits reinterpreted.
		let id_delta = self.id_delta[segment_id] as u16;
		let id_range_offset = self.id_range_offset[segment_id] as usize;
		if id_range_offset == 0 {
			return Some(code.wrapping_add(id_delta) as usize);
		}

		// id_range_offset is a byte distance from its own entry to this segment's list in
		// glyph_id_array, so halve it and skip the rest of the id_range_offset entries.
		let list_start = (id_range_offset / 2).checked_sub(self.id_range_offset.len() - segment_id)?;
		let glyph = *self.glyph_id_array.get(list_start + (code - start_code) as usize)?;
		if glyph == 0 {
			return Some(0);
		}

		Some(glyph.wrapping_add(id_delta) as usize)
	}
}

pub(super) trait CMapSubtable {
	const FORMAT: u16;
	fn char_to_glyph_index(&self, c: char) -> Option<usize>;
}
