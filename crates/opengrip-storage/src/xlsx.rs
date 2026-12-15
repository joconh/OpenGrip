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
                let len = reader.read_u16_aligned()?;
                let nlen = reader.read_u16_aligned()?;
                if len ^ nlen != 0xFFFF {
                    return Err(anyhow!(
                        "Invalid stored deflate block length complement ({len} vs {nlen})"
                    ));
                }
                for _ in 0..len as usize {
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

    // ---- Pure-Rust RFC 1951 test bitstream helpers ----

    struct TestBitWriter {
        bytes: Vec<u8>,
        bit_buf: u32,
        bit_count: u8,
    }

    impl TestBitWriter {
        fn new() -> Self {
            Self {
                bytes: Vec::new(),
                bit_buf: 0,
                bit_count: 0,
            }
        }

        fn write_bits(&mut self, val: u32, n: u8) {
            if n == 0 {
                return;
            }
            self.bit_buf |= (val & ((1u32 << n) - 1)) << self.bit_count;
            self.bit_count += n;
            while self.bit_count >= 8 {
                self.bytes.push((self.bit_buf & 0xFF) as u8);
                self.bit_buf >>= 8;
                self.bit_count -= 8;
            }
        }

        fn write_huffman(&mut self, code: u32, len: u8) {
            for i in (0..len).rev() {
                self.write_bits((code >> i) & 1, 1);
            }
        }

        fn align_byte(&mut self) {
            if self.bit_count > 0 {
                self.bytes.push((self.bit_buf & 0xFF) as u8);
                self.bit_buf = 0;
                self.bit_count = 0;
            }
        }

        fn write_u16_le(&mut self, v: u16) {
            self.align_byte();
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }

        fn finish(mut self) -> Vec<u8> {
            self.align_byte();
            self.bytes
        }
    }

    fn canonical_codes(lengths: &[u8]) -> Vec<(u32, u8)> {
        let mut bl_count = [0u32; 16];
        for &l in lengths {
            if l > 0 {
                bl_count[l as usize] += 1;
            }
        }
        let mut next_code = [0u32; 16];
        let mut code = 0u32;
        for bits in 1..16 {
            code = (code + bl_count[bits - 1]) << 1;
            next_code[bits] = code;
        }
        lengths
            .iter()
            .map(|&l| {
                if l == 0 {
                    (0, 0)
                } else {
                    let c = next_code[l as usize];
                    next_code[l as usize] += 1;
                    (c, l)
                }
            })
            .collect()
    }

    fn fixed_lit_codes() -> Vec<(u32, u8)> {
        let mut lens = vec![0u8; 288];
        for b in &mut lens[0..144] {
            *b = 8;
        }
        for b in &mut lens[144..256] {
            *b = 9;
        }
        for b in &mut lens[256..280] {
            *b = 7;
        }
        for b in &mut lens[280..288] {
            *b = 8;
        }
        canonical_codes(&lens)
    }

    fn deflate_fixed_literals(data: &[u8]) -> Vec<u8> {
        let codes = fixed_lit_codes();
        let mut w = TestBitWriter::new();
        w.write_bits(1, 1); // bfinal
        w.write_bits(1, 2); // btype = 1 (fixed)
        for &b in data {
            let (c, l) = codes[b as usize];
            w.write_huffman(c, l);
        }
        let (eob_c, eob_l) = codes[256];
        w.write_huffman(eob_c, eob_l);
        w.finish()
    }

    fn build_zip_with_methods(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut central_dir = Vec::new();

        for &(name, raw_data, method) in entries {
            let name_bytes = name.as_bytes();
            let crc = crc32_ieee(raw_data);
            let uncomp_size = raw_data.len() as u32;
            let payload: Vec<u8> = match method {
                8 => deflate_fixed_literals(raw_data),
                _ => raw_data.to_vec(),
            };
            let comp_size = payload.len() as u32;
            let local_offset = buf.len() as u32;

            buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            buf.extend_from_slice(&20u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&method.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&comp_size.to_le_bytes());
            buf.extend_from_slice(&uncomp_size.to_le_bytes());
            buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(name_bytes);
            buf.extend_from_slice(&payload);

            central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central_dir.extend_from_slice(&20u16.to_le_bytes());
            central_dir.extend_from_slice(&20u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&method.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&crc.to_le_bytes());
            central_dir.extend_from_slice(&comp_size.to_le_bytes());
            central_dir.extend_from_slice(&uncomp_size.to_le_bytes());
            central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u32.to_le_bytes());
            central_dir.extend_from_slice(&local_offset.to_le_bytes());
            central_dir.extend_from_slice(name_bytes);
        }

        let cd_offset = buf.len() as u32;
        let cd_size = central_dir.len() as u32;
        let count = entries.len() as u16;
        buf.extend_from_slice(&central_dir);

        buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&cd_size.to_le_bytes());
        buf.extend_from_slice(&cd_offset.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf
    }

    fn write_dynamic_block_abc(w: &mut TestBitWriter, bfinal: u32) {
        const CL_ORDER: [usize; 19] = [
            16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
        ];
        // Build a complete dynamic Huffman block exercising RLE symbols 16, 17, and 18.
        // hlit = 258 (0..=257): 'A'(65)..='D'(68) len=3, 256(EOB) len=2, 257(len=3) len=2
        // hdist = 2 (0..=1): dist 0 (d=1) len=1, dist 1 (d=2) len=1
        let mut cl_lens = [0u8; 19];
        cl_lens[1] = 3;
        cl_lens[2] = 3;
        cl_lens[3] = 3;
        cl_lens[16] = 3;
        cl_lens[17] = 2;
        cl_lens[18] = 2;
        let cl_codes = canonical_codes(&cl_lens);

        let mut lit_lens = vec![0u8; 258];
        for l in &mut lit_lens[65..=68] {
            *l = 3;
        }
        lit_lens[256] = 2;
        lit_lens[257] = 2;
        let lit_codes = canonical_codes(&lit_lens);
        let dist_codes = canonical_codes(&[1u8, 1u8]);

        w.write_bits(bfinal, 1);
        w.write_bits(2, 2); // btype = 2 (dynamic)
        w.write_bits(258 - 257, 5); // hlit
        w.write_bits(2 - 1, 5); // hdist
        w.write_bits(19 - 4, 4); // hclen = 19
        for &sym in &CL_ORDER {
            w.write_bits(cl_lens[sym] as u32, 3);
        }

        // Encode 258 lit_lens + 2 dist_lens = 260 lengths using 18, 3, 16, 17, 2, 1:
        // 0..65 -> 65 zeros via sym 18 (65 - 11 = 54)
        w.write_huffman(cl_codes[18].0, cl_codes[18].1);
        w.write_bits(54, 7);
        // 65 -> len 3
        w.write_huffman(cl_codes[3].0, cl_codes[3].1);
        // 66..69 -> repeat prev (3) x 3 via sym 16 (3 - 3 = 0)
        w.write_huffman(cl_codes[16].0, cl_codes[16].1);
        w.write_bits(0, 2);
        // 69..75 -> 6 zeros via sym 17 (6 - 3 = 3)
        w.write_huffman(cl_codes[17].0, cl_codes[17].1);
        w.write_bits(3, 3);
        // 75..213 -> 138 zeros via sym 18 (138 - 11 = 127)
        w.write_huffman(cl_codes[18].0, cl_codes[18].1);
        w.write_bits(127, 7);
        // 213..256 -> 43 zeros via sym 18 (43 - 11 = 32)
        w.write_huffman(cl_codes[18].0, cl_codes[18].1);
        w.write_bits(32, 7);
        // 256, 257 -> len 2, len 2
        w.write_huffman(cl_codes[2].0, cl_codes[2].1);
        w.write_huffman(cl_codes[2].0, cl_codes[2].1);
        // dist 0, 1 -> len 1, len 1
        w.write_huffman(cl_codes[1].0, cl_codes[1].1);
        w.write_huffman(cl_codes[1].0, cl_codes[1].1);

        // Payload: 'A','B','C','D', then back-ref (len=3, dist=2) => "ABCDCDC"
        for &b in b"ABCD" {
            let (c, l) = lit_codes[b as usize];
            w.write_huffman(c, l);
        }
        w.write_huffman(lit_codes[257].0, lit_codes[257].1); // length 3
        w.write_huffman(dist_codes[1].0, dist_codes[1].1); // dist 2
        w.write_huffman(lit_codes[256].0, lit_codes[256].1); // EOB
    }

    #[test]
    fn inflate_raw_btype0_stored_and_nlen_mismatch() {
        // Valid stored block
        let mut w = TestBitWriter::new();
        w.write_bits(1, 1); // bfinal
        w.write_bits(0, 2); // btype = 0
        w.write_u16_le(5);
        w.write_u16_le(!5u16);
        let mut bytes = w.finish();
        bytes.extend_from_slice(b"Hello");
        assert_eq!(inflate_raw(&bytes).unwrap(), b"Hello");

        // Mismatched len/nlen error
        let mut bad = TestBitWriter::new();
        bad.write_bits(1, 1);
        bad.write_bits(0, 2);
        bad.write_u16_le(5);
        bad.write_u16_le(0x1234); // invalid complement
        let mut bad_bytes = bad.finish();
        bad_bytes.extend_from_slice(b"Hello");
        let err = inflate_raw(&bad_bytes).unwrap_err();
        assert!(err.to_string().contains("length complement"));
    }

    #[test]
    fn inflate_raw_btype1_fixed_huffman_and_overlapping_lz77_rle() {
        let lit_codes = fixed_lit_codes();
        let dist_codes = canonical_codes(&[5u8; 32]);

        // Emit 'A', then overlapping copy (length=39, dist=1) -> "A".repeat(40)
        // Plus "ABC", then overlapping copy (length=57, dist=3) -> "ABC".repeat(20)
        // Plus UTF-8 bytes >= 144 (9-bit fixed codes) and distance with extra bits (dist=5)
        let mut w = TestBitWriter::new();
        w.write_bits(1, 1);
        w.write_bits(1, 2); // btype = 1
        // 'A'
        w.write_huffman(lit_codes[b'A' as usize].0, lit_codes[b'A' as usize].1);
        // length 39 = sym 273 (index 16, base 35, 3 extra bits = 4), dist 1 = sym 0 (0 extra bits)
        w.write_huffman(lit_codes[273].0, lit_codes[273].1);
        w.write_bits(4, 3);
        w.write_huffman(dist_codes[0].0, dist_codes[0].1);

        // "ABC"
        for &b in b"ABC" {
            w.write_huffman(lit_codes[b as usize].0, lit_codes[b as usize].1);
        }
        // length 57 = sym 275 (index 18, base 51, 3 extra bits = 6), dist 3 = sym 2 (0 extra bits)
        w.write_huffman(lit_codes[275].0, lit_codes[275].1);
        w.write_bits(6, 3);
        w.write_huffman(dist_codes[2].0, dist_codes[2].1);

        // Literal byte >= 144 (0xC3, 0xA9 = 'é')
        w.write_huffman(lit_codes[0xC3].0, lit_codes[0xC3].1);
        w.write_huffman(lit_codes[0xA9].0, lit_codes[0xA9].1);

        // Back-ref with extra distance bits: dist=6 (sym 4 = base 5, 1 extra bit = 1), len=3 (sym 257)
        // Last 6 bytes are "BCABé" (wait: "BC" + "AB" + 0xC3 + 0xA9 -> 6 bytes back is 'B', len 3 => "BCA")
        w.write_huffman(lit_codes[257].0, lit_codes[257].1);
        w.write_huffman(dist_codes[4].0, dist_codes[4].1);
        w.write_bits(1, 1);

        // EOB
        w.write_huffman(lit_codes[256].0, lit_codes[256].1);

        let out = inflate_raw(&w.finish()).unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(&[b'A'; 40]);
        for _ in 0..20 {
            expected.extend_from_slice(b"ABC");
        }
        expected.extend_from_slice(&[0xC3, 0xA9]);
        // 6 bytes back from end of expected: len-6..len-3
        let start = expected.len() - 6;
        let tail = expected[start..start + 3].to_vec();
        expected.extend_from_slice(&tail);
        assert_eq!(out, expected);
    }

    #[test]
    fn inflate_raw_btype2_dynamic_huffman_with_rle_16_17_18_and_multiblock() {
        // Standalone dynamic block
        let mut w = TestBitWriter::new();
        write_dynamic_block_abc(&mut w, 1);
        assert_eq!(inflate_raw(&w.finish()).unwrap(), b"ABCDCDC");

        // Multi-block stream: stored (bfinal=0) + fixed (bfinal=0) + dynamic (bfinal=1)
        let lit_codes = fixed_lit_codes();
        let mut m = TestBitWriter::new();
        // Block 1: stored "Hello, "
        m.write_bits(0, 1);
        m.write_bits(0, 2);
        m.write_u16_le(7);
        m.write_u16_le(!7u16);
        m.bytes.extend_from_slice(b"Hello, ");
        // Block 2: fixed "World-"
        m.write_bits(0, 1);
        m.write_bits(1, 2);
        for &b in b"World-" {
            m.write_huffman(lit_codes[b as usize].0, lit_codes[b as usize].1);
        }
        m.write_huffman(lit_codes[256].0, lit_codes[256].1);
        // Block 3: dynamic "ABCDCDC"
        write_dynamic_block_abc(&mut m, 1);

        assert_eq!(inflate_raw(&m.finish()).unwrap(), b"Hello, World-ABCDCDC");
    }

    #[test]
    fn inflate_raw_and_huffman_malformed_errors() {
        // BitReader::read_bits(0)
        let mut br = BitReader::new(&[]);
        assert_eq!(br.read_bits(0).unwrap(), 0);

        // Truncated EOF
        assert!(inflate_raw(&[]).is_err());

        // btype = 3 reserved/invalid
        let mut w3 = TestBitWriter::new();
        w3.write_bits(1, 1);
        w3.write_bits(3, 2);
        assert!(inflate_raw(&w3.finish()).is_err());

        // Invalid distance > output len
        let lit_codes = fixed_lit_codes();
        let dist_codes = canonical_codes(&[5u8; 32]);
        let mut wd = TestBitWriter::new();
        wd.write_bits(1, 1);
        wd.write_bits(1, 2);
        wd.write_huffman(lit_codes[b'X' as usize].0, lit_codes[b'X' as usize].1);
        wd.write_huffman(lit_codes[257].0, lit_codes[257].1); // len 3
        wd.write_huffman(dist_codes[3].0, dist_codes[3].1); // dist 4 > output len 1
        assert!(inflate_raw(&wd.finish()).is_err());

        // Invalid length symbol (286)
        let mut wl = TestBitWriter::new();
        wl.write_bits(1, 1);
        wl.write_bits(1, 2);
        wl.write_huffman(lit_codes[286].0, lit_codes[286].1);
        assert!(inflate_raw(&wl.finish()).is_err());

        // Invalid distance symbol (30)
        let mut wds = TestBitWriter::new();
        wds.write_bits(1, 1);
        wds.write_bits(1, 2);
        wds.write_huffman(lit_codes[b'X' as usize].0, lit_codes[b'X' as usize].1);
        wds.write_huffman(lit_codes[257].0, lit_codes[257].1);
        wds.write_huffman(dist_codes[30].0, dist_codes[30].1);
        assert!(inflate_raw(&wds.finish()).is_err());

        // Repeat code 16 with no previous length in dynamic block
        let mut wr = TestBitWriter::new();
        wr.write_bits(1, 1);
        wr.write_bits(2, 2); // dynamic
        wr.write_bits(0, 5); // hlit = 257
        wr.write_bits(0, 5); // hdist = 1
        wr.write_bits(0, 4); // hclen = 4 -> CL_ORDER[0..4] = [16, 17, 18, 0]
        wr.write_bits(1, 3); // cl_lens[16] = 1 -> code 0
        wr.write_bits(0, 3);
        wr.write_bits(0, 3);
        wr.write_bits(0, 3);
        wr.write_bits(0, 1); // emit sym 16 immediately with empty all_lens
        assert!(inflate_raw(&wr.finish()).is_err());

        // HuffmanTree invalid code length >= 16
        assert!(HuffmanTree::from_lengths(&[16]).is_err());

        // HuffmanTree::decode invalid code (all 1s on an empty tree)
        let empty_tree = HuffmanTree::from_lengths(&[0, 0]).unwrap();
        let mut br_ones = BitReader::new(&[0xFF, 0xFF, 0xFF]);
        assert!(empty_tree.decode(&mut br_ones).is_err());
    }

    #[test]
    fn parse_xlsx_bytes_handles_deflate_shared_strings_sparse_cells_wide_cols_and_sheet2_fallback()
    {
        let shared_strings_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="4" uniqueCount="4">
  <si><t>ColA</t></si>
  <si><r><t>Rich </t></r><r><t xml:space="preserve">Text</t></r></si>
  <si><t>A&#38;B &#x26; &#X41; &quot;q&quot; &apos;s&apos; &unknown; &amp; &lt;&gt;</t></si>
  <si><t>ColD</t></si>
</sst>"#;

        // Only xl/worksheets/sheet2.xml (no sheet1.xml) to exercise fallback discovery,
        // Deflate-compressed (method 8), sparse refs (A1..D1), self-closing <c r="B2"/>,
        // shared string OOB index, booleans t="b", and wide columns Z/AA/AAA.
        let sheet2_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
  <row r="1">
    <c r="A1" t="s"><v>0</v></c>
    <c r="B1" t="inlineStr"><is><t>ColB</t></is></c>
    <c r="C1" t="inlineStr"><is><t>ColC</t></is></c>
    <c r="D1" t="s"><v>3</v></c>
  </row>
  <row r="2">
    <c r="A2" t="s"><v>1</v></c>
    <c r="B2"/>
    <c r="C2" t="s"><v>999</v></c>
    <c r="D2" t="b"><v>1</v></c>
  </row>
  <row r="3">
    <c r="A3" t="s"><v>2</v></c>
    <c r="D3" t="b"><v>0</v></c>
  </row>
</sheetData></worksheet>"#;

        let zip = build_zip_with_methods(&[
            ("xl/sharedStrings.xml", shared_strings_xml.as_bytes(), 8),
            ("xl/worksheets/sheet2.xml", sheet2_xml.as_bytes(), 8),
        ]);

        let parsed = parse_xlsx_bytes(&zip).unwrap();
        assert_eq!(parsed.source_format, "Excel (.xlsx)");
        assert_eq!(parsed.headers, vec!["ColA", "ColB", "ColC", "ColD"]);
        assert_eq!(parsed.rows.len(), 2);
        assert_eq!(parsed.rows[0], vec!["Rich Text", "", "", "true"]);
        assert_eq!(
            parsed.rows[1],
            vec!["A&B & A \"q\" 's' &unknown; & <>", "", "", "false"]
        );

        // Wide columns > 26: Z (25), AA (26), AAA (702)
        let wide_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet><sheetData>
  <row r="1">
    <c r="A1" t="inlineStr"><is><t>first</t></is></c>
    <c r="Z1" t="inlineStr"><is><t>colZ</t></is></c>
    <c r="AA1" t="inlineStr"><is><t>colAA</t></is></c>
    <c r="AAA1" t="inlineStr"><is><t>colAAA</t></is></c>
  </row>
  <row r="2">
    <c r="AAA2"><v>702</v></c>
  </row>
</sheetData></worksheet>"#;
        let wide_zip =
            build_zip_with_methods(&[("xl/worksheets/sheet1.xml", wide_xml.as_bytes(), 8)]);
        let wide = parse_xlsx_bytes(&wide_zip).unwrap();
        assert_eq!(wide.headers.len(), 703);
        assert_eq!(wide.headers[0], "first");
        assert_eq!(wide.headers[25], "colZ");
        assert_eq!(wide.headers[26], "colAA");
        assert_eq!(wide.headers[702], "colAAA");
        assert_eq!(wide.rows[0].len(), 703);
        assert_eq!(wide.rows[0][702], "702");
    }

    #[test]
    fn crc32_col_letters_xml_escape_unescape_and_sheet_sanitization() {
        // IEEE 802.3 CRC-32 standard check vector
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);

        // col_index_to_letters <-> col_letters_to_index for 0..1000
        assert_eq!(col_index_to_letters(0), "A");
        assert_eq!(col_index_to_letters(25), "Z");
        assert_eq!(col_index_to_letters(26), "AA");
        assert_eq!(col_index_to_letters(701), "ZZ");
        assert_eq!(col_index_to_letters(702), "AAA");
        for i in 0..1000 {
            let letters = col_index_to_letters(i);
            assert_eq!(col_letters_to_index(&letters), i);
        }

        // xml_escape strips illegal control chars (\x00, \x01, \x1F) and preserves \t \n \r
        let escaped = xml_escape("a\x00b\x01c\x1Fd\te\nf\rg&<>\"'");
        assert_eq!(escaped, "abcd\te\nf\rg&amp;&lt;&gt;&quot;&apos;");
        assert_eq!(xml_unescape(&escaped), "abcd\te\nf\rg&<>\"'");
        assert_eq!(
            xml_unescape("dangling & without semi"),
            "dangling & without semi"
        );
        assert_eq!(xml_unescape("&#38;&#x26;&#X42;&custom;"), "&&B&custom;");

        // Sheet-name sanitization & non-finite Float handling
        let qr = QueryResult {
            columns: vec![ColumnMeta {
                name: "val".into(),
                type_name: "FLOAT".into(),
                nullable: Some(true),
            }],
            rows: vec![
                vec![CellValue::Float(f64::NAN)],
                vec![CellValue::Float(f64::INFINITY)],
            ],
            rows_affected: None,
            elapsed_ms: 0,
            truncated: false,
            messages: vec![],
        };

        // Long sheet name with illegal chars -> stripped & truncated to 31 chars
        let bytes1 = write_xlsx_bytes("A:B\\C/D?E*F[G]H_123456789012345678901234567890", &qr);
        let entries1 = extract_zip_entries(&bytes1).unwrap();
        let wb1 = String::from_utf8_lossy(&entries1["xl/workbook.xml"]);
        assert!(wb1.contains("name=\"ABCDEFGH_1234567890123456789012\""));
        let parsed1 = parse_xlsx_bytes(&bytes1).unwrap();
        assert_eq!(parsed1.rows[0][0], "NaN");
        assert_eq!(parsed1.rows[1][0], "inf");

        // Blank / only-illegal chars -> falls back to "Results"
        let bytes2 = write_xlsx_bytes(":\\/?*[]", &qr);
        let entries2 = extract_zip_entries(&bytes2).unwrap();
        let wb2 = String::from_utf8_lossy(&entries2["xl/workbook.xml"]);
        assert!(wb2.contains("name=\"Results\""));
    }

    #[test]
    fn write_and_parse_xlsx_file_and_corrupt_zip_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("report.xlsx");
        let qr = QueryResult {
            columns: vec![ColumnMeta {
                name: "n".into(),
                type_name: "INT".into(),
                nullable: Some(false),
            }],
            rows: vec![vec![CellValue::Int(7)]],
            rows_affected: None,
            elapsed_ms: 0,
            truncated: false,
            messages: vec![],
        };
        write_xlsx_file(&path, "Summary", &qr).unwrap();
        let parsed = parse_xlsx_file(&path).unwrap();
        assert_eq!(parsed.headers, vec!["n"]);
        assert_eq!(parsed.rows, vec![vec!["7"]]);

        // Corrupt / non-ZIP bytes
        assert!(parse_xlsx_bytes(b"not a zip at all").is_err());

        // Truncated ZIP
        let valid = write_xlsx_bytes("S", &qr);
        assert!(parse_xlsx_bytes(&valid[..20]).is_err());

        // Unsupported compression method (99)
        let unsup_zip = build_zip_with_methods(&[("xl/worksheets/sheet1.xml", b"data", 99)]);
        let err = parse_xlsx_bytes(&unsup_zip).unwrap_err();
        assert!(
            err.to_string()
                .contains("Unsupported ZIP compression method")
        );

        // Missing worksheet XML
        let no_sheet = build_zip_with_methods(&[("[Content_Types].xml", b"<Types/>", 0)]);
        let err = parse_xlsx_bytes(&no_sheet).unwrap_err();
        assert!(err.to_string().contains("No worksheet XML"));

        // Empty worksheet XML
        let empty_sheet = build_zip_with_methods(&[(
            "xl/worksheets/sheet1.xml",
            b"<worksheet><sheetData></sheetData></worksheet>",
            0,
        )]);
        let err = parse_xlsx_bytes(&empty_sheet).unwrap_err();
        assert!(err.to_string().contains("Excel worksheet is empty"));
    }
}
