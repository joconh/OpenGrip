use crate::dump::ParsedImportData;
use anyhow::{Result, anyhow};
use opengrip_core::{CellValue, QueryResult};
use std::collections::HashMap;
use std::path::Path;

/// Standard IEEE 802.3 CRC-32 checksum used by ZIP archives.
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Build a valid Store-mode ZIP archive in memory (zero external crates).
fn build_zip_store(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut central_dir = Vec::new();

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let local_offset = buf.len() as u32;

        // Local file header
        buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes()); // signature
        buf.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        buf.extend_from_slice(&0u16.to_le_bytes()); // flags
        buf.extend_from_slice(&0u16.to_le_bytes()); // compression method (0 = Store)
        buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
        buf.extend_from_slice(&0u16.to_le_bytes()); // mod date
        buf.extend_from_slice(&crc.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes()); // compressed size
        buf.extend_from_slice(&size.to_le_bytes()); // uncompressed size
        buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        buf.extend_from_slice(name_bytes);
        buf.extend_from_slice(data);

        // Central directory header
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // method = Store
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = buf.len() as u32;
    let cd_size = central_dir.len() as u32;
    let count = entries.len() as u16;
    buf.extend_from_slice(&central_dir);

    // End of central directory record
    buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // disk num
    buf.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&cd_size.to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

    buf
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Strip illegal XML 1.0 control chars except \t, \n, \r
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        if let Some(end) = rest.find(';') {
            let entity = &rest[1..end];
            match entity {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                e if e.starts_with("#x") || e.starts_with("#X") => {
                    if let Ok(code) = u32::from_str_radix(&e[2..], 16) {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
                e if e.starts_with('#') => {
                    if let Ok(code) = e[1..].parse::<u32>() {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &rest[end + 1..];
        } else {
            out.push_str(rest);
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Convert 0-based column index to Excel column letters (0 -> "A", 25 -> "Z", 26 -> "AA").
fn col_index_to_letters(mut idx: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// Convert Excel column letters to 0-based index ("A" -> 0, "AA" -> 26).
fn col_letters_to_index(letters: &str) -> usize {
    let mut idx = 0usize;
    for b in letters.bytes() {
        if b.is_ascii_alphabetic() {
            idx = idx * 26 + ((b.to_ascii_uppercase() - b'A') as usize + 1);
        }
    }
    idx.saturating_sub(1)
}

/// Export a `QueryResult` to a native Office Open XML (`.xlsx`) byte buffer.
pub fn write_xlsx_bytes(sheet_name: &str, result: &QueryResult) -> Vec<u8> {
    let safe_sheet: String = sheet_name
        .chars()
        .filter(|c| !matches!(c, ':' | '\\' | '/' | '?' | '*' | '[' | ']'))
        .take(31)
        .collect();
    let safe_sheet = if safe_sheet.trim().is_empty() {
        "Results".to_string()
    } else {
        safe_sheet
    };

    let mut sheet_xml = String::with_capacity(4096);
    sheet_xml.push_str(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );

    // Row 1: bold header cells (style s="1")
    sheet_xml.push_str("<row r=\"1\">");
    for (col_idx, col) in result.columns.iter().enumerate() {
        let cell_ref = format!("{}1", col_index_to_letters(col_idx));
        sheet_xml.push_str(&format!(
            "<c r=\"{cell_ref}\" s=\"1\" t=\"inlineStr\"><is><t>{}</t></is></c>",
            xml_escape(&col.name)
        ));
    }
    sheet_xml.push_str("</row>");

    // Data rows (row 2+)
    for (row_idx, row) in result.rows.iter().enumerate() {
        let r = row_idx + 2;
        sheet_xml.push_str(&format!("<row r=\"{r}\">"));
        for (col_idx, val) in row.iter().enumerate() {
            let cell_ref = format!("{}{r}", col_index_to_letters(col_idx));
            match val {
                CellValue::Null => {}
                CellValue::Int(n) => {
                    sheet_xml.push_str(&format!("<c r=\"{cell_ref}\"><v>{n}</v></c>"));
                }
                CellValue::Float(f) if f.is_finite() => {
                    sheet_xml.push_str(&format!("<c r=\"{cell_ref}\"><v>{f}</v></c>"));
                }
                CellValue::Bool(b) => {
                    let v = if *b { 1 } else { 0 };
                    sheet_xml.push_str(&format!("<c r=\"{cell_ref}\" t=\"b\"><v>{v}</v></c>"));
                }
                other => {
                    sheet_xml.push_str(&format!(
                        "<c r=\"{cell_ref}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        xml_escape(&other.display_text())
                    ));
                }
            }
        }
        sheet_xml.push_str("</row>");
    }

    sheet_xml.push_str("</sheetData></worksheet>");

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let workbook_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="{}" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
        xml_escape(&safe_sheet)
    );

    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2">
    <font><sz val="11"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><name val="Calibri"/></font>
  </fonts>
  <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
  <borders count="1"><border/></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="2">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
  </cellXfs>
</styleSheet>"#;

    build_zip_store(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook_xml.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
        ("xl/styles.xml", styles_xml.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
    ])
}

/// Write a `QueryResult` to a `.xlsx` file on disk.
pub fn write_xlsx_file(path: &Path, sheet_name: &str, result: &QueryResult) -> Result<()> {
    let bytes = write_xlsx_bytes(sheet_name, result);
    std::fs::write(path, bytes)?;
    Ok(())
}

// ============================================================================
// Pure-Rust ZIP + RFC 1951 Deflate (Inflate) reader for `.xlsx` files
// ============================================================================

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u32,
    bit_count: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure_bits(&mut self, n: u8) -> Result<()> {
        while self.bit_count < n {
            let b = *self
                .data
                .get(self.byte_pos)
                .ok_or_else(|| anyhow!("Unexpected EOF in deflate stream"))?;
            self.byte_pos += 1;
            self.bit_buf |= (b as u32) << self.bit_count;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u8) -> Result<u32> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure_bits(n)?;
        let val = self.bit_buf & ((1u32 << n) - 1);
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let discard = self.bit_count % 8;
        self.bit_buf >>= discard;
        self.bit_count -= discard;
    }

    fn read_u16_aligned(&mut self) -> Result<u16> {
        self.align_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }
}

struct HuffmanTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffmanTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len as usize >= counts.len() {
                return Err(anyhow!("Invalid Huffman code length {len}"));
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..16 {
            offsets[bits] = total;
            total += counts[bits];
        }
        let mut symbols = vec![0u16; total as usize];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize] as usize;
                offsets[len as usize] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..16 {
            code |= reader.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return self
                    .symbols
                    .get((index + (code - first)) as usize)
                    .copied()
                    .ok_or_else(|| anyhow!("Huffman symbol out of range"));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(anyhow!("Invalid Huffman code in deflate stream"))
    }
}

fn inflate_raw(input: &[u8]) -> Result<Vec<u8>> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut reader = BitReader::new(input);
    let mut out = Vec::new();

    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                let len = reader.read_u16_aligned()? as usize;
                let _nlen = reader.read_u16_aligned()?;
                for _ in 0..len {
                    out.push(reader.read_bits(8)? as u8);
                }
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    let mut lit_lens = vec![0u8; 288];
                    for b in &mut lit_lens[0..144] {
                        *b = 8;
                    }
                    for b in &mut lit_lens[144..256] {
                        *b = 9;
                    }
                    for b in &mut lit_lens[256..280] {
                        *b = 7;
                    }
                    for b in &mut lit_lens[280..288] {
                        *b = 8;
                    }
                    let dist_lens = vec![5u8; 32];
                    (
                        HuffmanTree::from_lengths(&lit_lens)?,
                        HuffmanTree::from_lengths(&dist_lens)?,
                    )
                } else {
                    let hlit = reader.read_bits(5)? as usize + 257;
                    let hdist = reader.read_bits(5)? as usize + 1;
                    let hclen = reader.read_bits(4)? as usize + 4;
                    let mut cl_lens = [0u8; 19];
                    for i in 0..hclen {
                        cl_lens[CL_ORDER[i]] = reader.read_bits(3)? as u8;
                    }
                    let cl_tree = HuffmanTree::from_lengths(&cl_lens)?;
                    let mut all_lens = Vec::with_capacity(hlit + hdist);
                    while all_lens.len() < hlit + hdist {
                        let sym = cl_tree.decode(&mut reader)?;
                        match sym {
                            0..=15 => all_lens.push(sym as u8),
                            16 => {
                                let prev = *all_lens.last().ok_or_else(|| {
                                    anyhow!("Repeat code with no previous length")
                                })?;
                                let repeat = reader.read_bits(2)? as usize + 3;
                                all_lens.resize(all_lens.len() + repeat, prev);
                            }
                            17 => {
                                let repeat = reader.read_bits(3)? as usize + 3;
                                all_lens.resize(all_lens.len() + repeat, 0);
                            }
                            18 => {
                                let repeat = reader.read_bits(7)? as usize + 11;
                                all_lens.resize(all_lens.len() + repeat, 0);
                            }
                            _ => return Err(anyhow!("Invalid code-length symbol {sym}")),
                        }
                    }
                    (
                        HuffmanTree::from_lengths(&all_lens[..hlit])?,
                        HuffmanTree::from_lengths(&all_lens[hlit..hlit + hdist])?,
                    )
                };

                loop {
                    let sym = lit_tree.decode(&mut reader)?;
                    if sym < 256 {
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let len_idx = (sym - 257) as usize;
                        if len_idx >= LEN_BASE.len() {
                            return Err(anyhow!("Invalid length symbol {sym}"));
                        }
                        let length = LEN_BASE[len_idx] as usize
                            + reader.read_bits(LEN_EXTRA[len_idx])? as usize;
                        let dist_sym = dist_tree.decode(&mut reader)? as usize;
                        if dist_sym >= DIST_BASE.len() {
                            return Err(anyhow!("Invalid distance symbol {dist_sym}"));
                        }
                        let dist = DIST_BASE[dist_sym] as usize
                            + reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
                        if dist == 0 || dist > out.len() {
                            return Err(anyhow!("Invalid deflate back-reference distance {dist}"));
                        }
                        for _ in 0..length {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    }
                }
            }
            _ => return Err(anyhow!("Unsupported deflate block type {btype}")),
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}

fn read_u16_le(data: &[u8], off: usize) -> Result<u16> {
    let slice = data
        .get(off..off + 2)
        .ok_or_else(|| anyhow!("Truncated ZIP header"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(data: &[u8], off: usize) -> Result<u32> {
    let slice = data
        .get(off..off + 4)
        .ok_or_else(|| anyhow!("Truncated ZIP header"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Extract all files from a ZIP archive (Store & Deflate) into a `HashMap<path, bytes>`.
fn extract_zip_entries(zip: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    // Locate End of Central Directory (EOCD) scanning backwards
    let min_eocd = zip.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    if zip.len() >= 22 {
        for pos in (min_eocd..=zip.len() - 22).rev() {
            if read_u32_le(zip, pos)? == 0x0605_4b50 {
                eocd_pos = Some(pos);
                break;
            }
        }
    }
    let eocd = eocd_pos.ok_or_else(|| anyhow!("Not a valid .xlsx / ZIP archive"))?;
    let entry_count = read_u16_le(zip, eocd + 10)? as usize;
    let mut cd_off = read_u32_le(zip, eocd + 16)? as usize;

    let mut files = HashMap::new();
    for _ in 0..entry_count {
        if read_u32_le(zip, cd_off)? != 0x0201_4b50 {
            break;
        }
        let method = read_u16_le(zip, cd_off + 10)?;
        let comp_size = read_u32_le(zip, cd_off + 20)? as usize;
        let name_len = read_u16_le(zip, cd_off + 28)? as usize;
        let extra_len = read_u16_le(zip, cd_off + 30)? as usize;
        let comment_len = read_u16_le(zip, cd_off + 32)? as usize;
        let local_off = read_u32_le(zip, cd_off + 42)? as usize;

        let name = String::from_utf8_lossy(
            zip.get(cd_off + 46..cd_off + 46 + name_len)
                .ok_or_else(|| anyhow!("Truncated ZIP entry name"))?,
        )
        .to_string();
        cd_off += 46 + name_len + extra_len + comment_len;

        if read_u32_le(zip, local_off)? != 0x0403_4b50 {
            continue;
        }
        let l_name_len = read_u16_le(zip, local_off + 26)? as usize;
        let l_extra_len = read_u16_le(zip, local_off + 28)? as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let raw = zip
            .get(data_start..data_start + comp_size)
            .ok_or_else(|| anyhow!("Truncated ZIP entry payload for {name}"))?;

        let decoded = match method {
            0 => raw.to_vec(),
            8 => inflate_raw(raw)?,
            other => {
                return Err(anyhow!(
                    "Unsupported ZIP compression method {other} for {name}"
                ));
            }
        };
        files.insert(name, decoded);
    }

    Ok(files)
}

fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(si_start) = rest.find("<si") {
        let after_si = &rest[si_start..];
        let Some(si_end) = after_si.find("</si>") else {
            break;
        };
        let si_body = &after_si[..si_end];
        let mut combined = String::new();
        let mut inner = si_body;
        while let Some(t_start) = inner.find("<t") {
            let after_t = &inner[t_start..];
            let Some(gt) = after_t.find('>') else {
                break;
            };
            let content_start = &after_t[gt + 1..];
            let Some(t_end) = content_start.find("</t>") else {
                break;
            };
            combined.push_str(&xml_unescape(&content_start[..t_end]));
            inner = &content_start[t_end + 4..];
        }
        out.push(combined);
        rest = &after_si[si_end + 5..];
    }
    out
}

fn extract_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let needle = format!("{attr}=\"");
    let pos = tag.find(&needle)?;
    let val_start = &tag[pos + needle.len()..];
    let end = val_start.find('"')?;
    Some(&val_start[..end])
}

/// Parse an `.xlsx` byte buffer into `ParsedImportData` (first worksheet).
pub fn parse_xlsx_bytes(bytes: &[u8]) -> Result<ParsedImportData> {
    let entries = extract_zip_entries(bytes)?;
    let shared_strings = entries
        .get("xl/sharedStrings.xml")
        .map(|b| parse_shared_strings(&String::from_utf8_lossy(b)))
        .unwrap_or_default();

    let sheet_bytes = entries
        .get("xl/worksheets/sheet1.xml")
        .or_else(|| {
            entries
                .iter()
                .find(|(k, _)| k.starts_with("xl/worksheets/sheet") && k.ends_with(".xml"))
                .map(|(_, v)| v)
        })
        .ok_or_else(|| anyhow!("No worksheet XML found inside .xlsx archive"))?;
    let sheet_xml = String::from_utf8_lossy(sheet_bytes);

    let mut all_rows: Vec<Vec<String>> = Vec::new();
    let mut rest = sheet_xml.as_ref();
    while let Some(row_pos) = rest.find("<row") {
        let after_row = &rest[row_pos..];
        let Some(row_end) = after_row.find("</row>") else {
            break;
        };
        let row_body = &after_row[..row_end];
        let mut cells: Vec<String> = Vec::new();
        let mut c_rest = row_body;
        let mut next_col_idx = 0usize;

        while let Some(c_pos) = c_rest.find("<c ") {
            let after_c = &c_rest[c_pos..];
            let Some(tag_end) = after_c.find('>') else {
                break;
            };
            let open_tag = &after_c[..=tag_end];
            let is_self_closing = open_tag.ends_with("/>");

            let col_idx = extract_attr(open_tag, "r")
                .map(|r| {
                    let letters: String =
                        r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
                    col_letters_to_index(&letters)
                })
                .unwrap_or(next_col_idx);
            let cell_type = extract_attr(open_tag, "t").unwrap_or("");

            let (cell_body, advance) = if is_self_closing {
                ("", tag_end + 1)
            } else if let Some(c_close) = after_c.find("</c>") {
                (&after_c[tag_end + 1..c_close], c_close + 4)
            } else {
                break;
            };

            let val = if cell_type == "inlineStr" {
                let mut text = String::new();
                let mut t_rest = cell_body;
                while let Some(ts) = t_rest.find("<t") {
                    let at = &t_rest[ts..];
                    let Some(gt) = at.find('>') else { break };
                    let cs = &at[gt + 1..];
                    let Some(te) = cs.find("</t>") else { break };
                    text.push_str(&xml_unescape(&cs[..te]));
                    t_rest = &cs[te + 4..];
                }
                text
            } else if let (Some(vs), Some(ve)) = (cell_body.find("<v>"), cell_body.find("</v>")) {
                let raw_v = xml_unescape(&cell_body[vs + 3..ve]);
                match cell_type {
                    "s" => raw_v
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared_strings.get(idx))
                        .cloned()
                        .unwrap_or_default(),
                    "b" => {
                        if raw_v.trim() == "1" {
                            "true".to_string()
                        } else {
                            "false".to_string()
                        }
                    }
                    _ => raw_v,
                }
            } else {
                String::new()
            };

            if cells.len() <= col_idx {
                cells.resize(col_idx + 1, String::new());
            }
            cells[col_idx] = val;
            next_col_idx = col_idx + 1;
            c_rest = &after_c[advance..];
        }

        if !cells.is_empty() {
            all_rows.push(cells);
        }
        rest = &after_row[row_end + 6..];
    }

    if all_rows.is_empty() {
        return Err(anyhow!("Excel worksheet is empty"));
    }

    let headers = all_rows.remove(0);
    let col_count = headers.len();
    for r in &mut all_rows {
        r.resize(col_count, String::new());
    }

    Ok(ParsedImportData {
        source_format: "Excel (.xlsx)".to_string(),
        headers,
        rows: all_rows,
    })
}

/// Parse an `.xlsx` file from disk into `ParsedImportData`.
pub fn parse_xlsx_file(path: &Path) -> Result<ParsedImportData> {
    let bytes = std::fs::read(path)?;
    parse_xlsx_bytes(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::ColumnMeta;

    #[test]
    fn roundtrips_xlsx_export_and_import() {
        let result = QueryResult {
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    type_name: "INT".into(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "name".into(),
                    type_name: "TEXT".into(),
                    nullable: Some(true),
                },
                ColumnMeta {
                    name: "price".into(),
                    type_name: "FLOAT".into(),
                    nullable: Some(false),
                },
                ColumnMeta {
                    name: "active".into(),
                    type_name: "BOOL".into(),
                    nullable: Some(false),
                },
            ],
            rows: vec![
                vec![
                    CellValue::Int(1),
                    CellValue::Text("Café & <Tea>".into()),
                    CellValue::Float(12.5),
                    CellValue::Bool(true),
                ],
                vec![
                    CellValue::Int(2),
                    CellValue::Null,
                    CellValue::Float(0.0),
                    CellValue::Bool(false),
                ],
            ],
            rows_affected: None,
            elapsed_ms: 1,
            truncated: false,
            messages: Vec::new(),
        };

        let bytes = write_xlsx_bytes("Products: 2026", &result);
        assert!(bytes.starts_with(b"PK\x03\x04"));

        let parsed = parse_xlsx_bytes(&bytes).expect("should parse written xlsx");
        assert_eq!(parsed.source_format, "Excel (.xlsx)");
        assert_eq!(parsed.headers, vec!["id", "name", "price", "active"]);
        assert_eq!(parsed.rows.len(), 2);
        assert_eq!(parsed.rows[0], vec!["1", "Café & <Tea>", "12.5", "true"]);
        assert_eq!(parsed.rows[1], vec!["2", "", "0", "false"]);
    }
}
