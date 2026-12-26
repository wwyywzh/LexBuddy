use anyhow::{bail, Context, Result};
use encoding_rs::{Encoding, GBK, UTF_16LE, UTF_8};
use flate2::read::ZlibDecoder;
use percent_encoding::percent_decode_str;
use regex::Regex;
use ripemd::{Digest, Ripemd128};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use crate::mdx::lzo::decompress_lzo1x;

const MAX_DECOMP_BYTES: usize = 64 * 1024 * 1024;
const MAX_BLOCK_CACHE_ENTRIES: usize = 8;
const MAX_BLOCK_CACHE_BYTES: usize = 16 * 1024 * 1024;

static RE_SOUND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)href\s*=\s*["']sound://([^"']+)["']"#).unwrap());
static RE_SOUND_SRC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bsrc\s*=\s*["']sound://([^"']+)["']"#).unwrap());
static RE_ENTRY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)href\s*=\s*["']entry://([^"'#]+)(?:#[^"']*)?["']"#).unwrap());
static RE_ASSET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b(src|href)\s*=\s*["']([^"']+)["']"#).unwrap());
static RE_CSS_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)url\(\s*(['"]?)([^)'"]+)['"]?\s*\)"#).unwrap());

struct BlockCache {
    entries: VecDeque<((PathBuf, u64), Arc<Vec<u8>>)>,
    total_bytes: usize,
}

impl BlockCache {
    fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn get(&mut self, key: &(PathBuf, u64)) -> Option<Arc<Vec<u8>>> {
        let idx = self.entries.iter().position(|(k, _)| k == key)?;
        let item = self.entries.remove(idx)?;
        let data = Arc::clone(&item.1);
        self.entries.push_back(item);
        Some(data)
    }

    fn insert(&mut self, key: (PathBuf, u64), data: Arc<Vec<u8>>) {
        let size = data.len();
        if size > MAX_BLOCK_CACHE_BYTES {
            return;
        }
        if let Some(idx) = self.entries.iter().position(|(k, _)| *k == key) {
            if let Some((_, old)) = self.entries.remove(idx) {
                self.total_bytes = self.total_bytes.saturating_sub(old.len());
            }
        }
        self.entries.push_back((key, data));
        self.total_bytes += size;
        while self.entries.len() > MAX_BLOCK_CACHE_ENTRIES || self.total_bytes > MAX_BLOCK_CACHE_BYTES {
            if let Some((_, evicted)) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.len());
            } else {
                break;
            }
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

static BLOCK_CACHE: LazyLock<Mutex<BlockCache>> = LazyLock::new(|| Mutex::new(BlockCache::new()));

/// Release cached decompressed MDX/MDD record blocks (e.g., when entering tray deep sleep).
pub fn clear_block_cache() {
    if let Ok(mut cache) = BLOCK_CACHE.lock() {
        cache.clear();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordBlockMeta {
    pub file_offset: u64,
    pub comp_size: u64,
    pub decomp_size: u64,
    pub decomp_offset: u64,
}

#[derive(Debug, Clone)]
pub struct ParsedMdictHeader {
    pub title: String,
    pub description: String,
    pub encoding: String,
    pub version: f32,
    pub encrypt: u32,
    pub is_mdd: bool,
}

#[derive(Debug, Clone)]
pub struct IndexedKeyEntry {
    pub key: String,
    pub offset: u64,
    pub length: u64,
}

#[derive(Debug, Clone)]
pub struct ParsedMdictIndex {
    pub header: ParsedMdictHeader,
    pub entries: Vec<IndexedKeyEntry>,
    pub record_blocks: Vec<RecordBlockMeta>,
}

/// Fast-decrypt used by MDict v2.0 encrypted key-block-info buffers.
pub fn fast_decrypt(data: &mut [u8], key: &[u8]) {
    let mut previous: u8 = 0x36;
    for (i, b) in data.iter_mut().enumerate() {
        let orig = *b;
        let swapped = orig.rotate_left(4);
        *b = swapped ^ previous ^ (i as u8) ^ key[i % key.len()];
        previous = orig;
    }
}

fn read_u32_be<R: Read>(r: &mut R) -> Result<u32> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf)?;
    Ok(u32::from_be_bytes(buf))
}

fn read_u64_be<R: Read>(r: &mut R) -> Result<u64> {
    let mut buf = [0u8; 8];
    r.read_exact(&mut buf)?;
    Ok(u64::from_be_bytes(buf))
}

fn read_num_be<R: Read>(r: &mut R, width: usize) -> Result<u64> {
    if width == 8 {
        read_u64_be(r)
    } else {
        Ok(read_u32_be(r)? as u64)
    }
}

fn read_num_from_slice(slice: &[u8], pos: &mut usize, width: usize) -> Result<u64> {
    if *pos + width > slice.len() {
        bail!("Unexpected EOF reading {}-byte integer", width);
    }
    let val = if width == 8 {
        u64::from_be_bytes(slice[*pos..*pos + 8].try_into().unwrap())
    } else {
        u32::from_be_bytes(slice[*pos..*pos + 4].try_into().unwrap()) as u64
    };
    *pos += width;
    Ok(val)
}

fn decompress_block(block: &[u8], expected_decomp_size: usize) -> Result<Vec<u8>> {
    if block.len() < 8 {
        bail!("MDict compressed block too small ({} bytes)", block.len());
    }
    let comp_type = u32::from_le_bytes(block[0..4].try_into().unwrap());
    // bytes 4..8 are Adler-32 checksum of uncompressed data
    let payload = &block[8..];
    match comp_type {
        0 => Ok(payload.to_vec()),
        1 => decompress_lzo1x(payload, expected_decomp_size),
        2 => {
            let mut decoder = ZlibDecoder::new(payload).take((MAX_DECOMP_BYTES as u64) + 1);
            let mut out = Vec::with_capacity(expected_decomp_size.min(16 * 1024 * 1024));
            decoder
                .read_to_end(&mut out)
                .context("Failed to zlib-decompress MDict block")?;
            if out.len() > MAX_DECOMP_BYTES {
                bail!(
                    "MDict zlib decompressed block exceeds safety limit ({} bytes)",
                    MAX_DECOMP_BYTES
                );
            }
            Ok(out)
        }
        other => bail!("Unsupported MDict compression type: {}", other),
    }
}

fn decode_text(bytes: &[u8], encoding_name: &str) -> String {
    let enc_upper = encoding_name.to_ascii_uppercase();
    if enc_upper.contains("UTF-16") || enc_upper == "UTF16" {
        let (cow, _, _) = UTF_16LE.decode(bytes);
        cow.into_owned()
    } else if enc_upper.contains("GBK") || enc_upper.contains("GB2312") || enc_upper.contains("GB18030") {
        let (cow, _, _) = GBK.decode(bytes);
        cow.into_owned()
    } else if let Some(enc) = Encoding::for_label(encoding_name.as_bytes()) {
        let (cow, _, _) = enc.decode(bytes);
        cow.into_owned()
    } else {
        let (cow, _, _) = UTF_8.decode(bytes);
        cow.into_owned()
    }
}

fn escape_html_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn extract_xml_attr(xml: &str, attr: &str) -> Option<String> {
    let xml_bytes = xml.as_bytes();
    let attr_lower = attr.to_ascii_lowercase();
    let attr_bytes = attr_lower.as_bytes();
    let mut i = 0usize;
    while i + attr_bytes.len() < xml_bytes.len() {
        let prev_ok = i == 0 || {
            let c = xml_bytes[i - 1];
            c.is_ascii_whitespace() || c == b'<'
        };
        if prev_ok
            && xml_bytes[i..i + attr_bytes.len()].eq_ignore_ascii_case(attr_bytes)
        {
            let mut j = i + attr_bytes.len();
            while j < xml_bytes.len() && xml_bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < xml_bytes.len() && xml_bytes[j] == b'=' {
                j += 1;
                while j < xml_bytes.len() && xml_bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < xml_bytes.len() && (xml_bytes[j] == b'"' || xml_bytes[j] == b'\'') {
                    let quote = xml_bytes[j] as char;
                    let start = j + 1;
                    if let Some(rel_end) = xml[start..].find(quote) {
                        let raw = &xml[start..start + rel_end];
                        return Some(
                            raw.replace("&quot;", "\"")
                                .replace("&apos;", "'")
                                .replace("&lt;", "<")
                                .replace("&gt;", ">")
                                .replace("&amp;", "&"),
                        );
                    }
                }
            }
        }
        i += 1;
    }
    None
}

/// Parse an `.mdx` or `.mdd` file completely into its keyword index and record block table.
/// This only decompresses the keyword index (fast) and never decompresses the record bodies.
pub fn parse_mdict_index(path: &Path, is_mdd: bool) -> Result<ParsedMdictIndex> {
    let mut file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let file_len = file.metadata()?.len();

    // 1. Header XML
    let header_len = read_u32_be(&mut file)? as usize;
    if header_len == 0 || header_len > 16 * 1024 * 1024 || (header_len as u64) > file_len {
        bail!("Invalid MDict header length: {}", header_len);
    }
    let mut header_bytes = vec![0u8; header_len];
    file.read_exact(&mut header_bytes)?;
    let _header_adler = read_u32_be(&mut file)?;

    let (header_xml_cow, _, _) = UTF_16LE.decode(&header_bytes);
    let header_xml = header_xml_cow.trim_end_matches('\0');

    let version: f32 = extract_xml_attr(header_xml, "GeneratedByEngineVersion")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(2.0);
    if version >= 3.0 {
        bail!("MDict v3.0 format (version {}) is not supported yet.", version);
    }
    let encrypt: u32 = extract_xml_attr(header_xml, "Encrypted")
        .and_then(|v| {
            let trimmed = v.trim();
            if trimmed.eq_ignore_ascii_case("yes") {
                Some(1)
            } else if trimmed.eq_ignore_ascii_case("no") || trimmed.is_empty() {
                Some(0)
            } else {
                trimmed.parse().ok()
            }
        })
        .unwrap_or(0);

    if (encrypt & 1) != 0 {
        bail!("This MDict file uses passcode encryption (Encrypted=1), which is not supported.");
    }

    let encoding = if is_mdd {
        "UTF-16".to_string()
    } else {
        extract_xml_attr(header_xml, "Encoding")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "UTF-8".to_string())
    };

    let fallback_title = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Untitled Dictionary".to_string());
    let title = extract_xml_attr(header_xml, "Title")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Title (No HTML code allowed)"))
        .unwrap_or(fallback_title);
    let description = extract_xml_attr(header_xml, "Description")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let header = ParsedMdictHeader {
        title,
        description,
        encoding: encoding.clone(),
        version,
        encrypt,
        is_mdd,
    };

    let num_width: usize = if version >= 2.0 { 8 } else { 4 };
    let is_utf16 = encoding.to_ascii_uppercase().contains("UTF-16")
        || encoding.to_ascii_uppercase() == "UTF16";

    // 2. Key section header
    let num_key_blocks = read_num_be(&mut file, num_width)?;
    let _num_entries = read_num_be(&mut file, num_width)?;
    let key_block_info_decomp_size = if version >= 2.0 {
        read_num_be(&mut file, num_width)? as usize
    } else {
        0
    };
    let key_block_info_size = read_num_be(&mut file, num_width)? as usize;
    let key_block_size = read_num_be(&mut file, num_width)? as usize;
    if version >= 2.0 {
        let _key_header_checksum = read_u32_be(&mut file)?;
    }

    if num_key_blocks > 10_000_000 {
        bail!("Invalid MDict num_key_blocks: {}", num_key_blocks);
    }
    if (key_block_info_size as u64) > file_len || key_block_info_size > MAX_DECOMP_BYTES {
        bail!("Invalid MDict key_block_info_size: {}", key_block_info_size);
    }
    if (key_block_size as u64) > file_len || key_block_size > 512 * 1024 * 1024 {
        bail!("Invalid MDict key_block_size: {}", key_block_size);
    }

    // 3. Key block info table
    let mut key_block_info_raw = vec![0u8; key_block_info_size];
    file.read_exact(&mut key_block_info_raw)?;

    let key_block_info_bytes = if version >= 2.0 {
        if (encrypt & 2) != 0 {
            if key_block_info_raw.len() < 8 {
                bail!("Encrypted key block info too short");
            }
            let mut hasher = Ripemd128::new();
            hasher.update(&key_block_info_raw[4..8]);
            hasher.update([0x95u8, 0x36, 0x00, 0x00]);
            let key = hasher.finalize();
            fast_decrypt(&mut key_block_info_raw[8..], &key);
        }
        decompress_block(&key_block_info_raw, key_block_info_decomp_size)?
    } else {
        key_block_info_raw
    };

    let mut key_block_sizes: Vec<(u64, u64)> =
        Vec::with_capacity((num_key_blocks as usize).min(65_536));
    let mut pos = 0usize;
    let text_term_units: usize = if version >= 2.0 { 1 } else { 0 };
    let unit_bytes: usize = if is_utf16 { 2 } else { 1 };

    for _ in 0..num_key_blocks {
        let _block_entries = read_num_from_slice(&key_block_info_bytes, &mut pos, num_width)?;
        let first_len = if version >= 2.0 {
            if pos + 2 > key_block_info_bytes.len() {
                bail!("Truncated key block info (first_len)");
            }
            let v = u16::from_be_bytes([key_block_info_bytes[pos], key_block_info_bytes[pos + 1]]) as usize;
            pos += 2;
            v
        } else {
            if pos + 1 > key_block_info_bytes.len() {
                bail!("Truncated key block info (v1 first_len)");
            }
            let v = key_block_info_bytes[pos] as usize;
            pos += 1;
            v
        };
        let skip_first = first_len
            .checked_add(text_term_units)
            .and_then(|n| n.checked_mul(unit_bytes))
            .ok_or_else(|| anyhow::anyhow!("Key block info first_len overflow"))?;
        pos = pos
            .checked_add(skip_first)
            .filter(|&p| p <= key_block_info_bytes.len())
            .ok_or_else(|| anyhow::anyhow!("Truncated key block info (first word)"))?;

        let last_len = if version >= 2.0 {
            if pos + 2 > key_block_info_bytes.len() {
                bail!("Truncated key block info (last_len)");
            }
            let v = u16::from_be_bytes([key_block_info_bytes[pos], key_block_info_bytes[pos + 1]]) as usize;
            pos += 2;
            v
        } else {
            if pos + 1 > key_block_info_bytes.len() {
                bail!("Truncated key block info (v1 last_len)");
            }
            let v = key_block_info_bytes[pos] as usize;
            pos += 1;
            v
        };
        let skip_last = last_len
            .checked_add(text_term_units)
            .and_then(|n| n.checked_mul(unit_bytes))
            .ok_or_else(|| anyhow::anyhow!("Key block info last_len overflow"))?;
        pos = pos
            .checked_add(skip_last)
            .filter(|&p| p <= key_block_info_bytes.len())
            .ok_or_else(|| anyhow::anyhow!("Truncated key block info (last word)"))?;

        let comp_size = read_num_from_slice(&key_block_info_bytes, &mut pos, num_width)?;
        let decomp_size = read_num_from_slice(&key_block_info_bytes, &mut pos, num_width)?;
        key_block_sizes.push((comp_size, decomp_size));
    }

    // 4. Read and parse all key blocks
    let mut all_key_blocks = vec![0u8; key_block_size];
    file.read_exact(&mut all_key_blocks)?;

    let mut raw_entries: Vec<(u64, String)> = Vec::new();
    let mut kb_offset = 0usize;
    for (comp_size, decomp_size) in key_block_sizes {
        let cs = comp_size as usize;
        if kb_offset + cs > all_key_blocks.len() {
            bail!("Key block out of bounds");
        }
        let decomp = decompress_block(&all_key_blocks[kb_offset..kb_offset + cs], decomp_size as usize)?;
        kb_offset += cs;

        let mut p = 0usize;
        while p < decomp.len() {
            let record_offset = read_num_from_slice(&decomp, &mut p, num_width)?;
            let key_start = p;
            if is_utf16 {
                while p + 1 < decomp.len() && !(decomp[p] == 0 && decomp[p + 1] == 0) {
                    p += 2;
                }
                let word = decode_text(&decomp[key_start..p], &encoding);
                p = (p + 2).min(decomp.len());
                raw_entries.push((record_offset, word));
            } else {
                while p < decomp.len() && decomp[p] != 0 {
                    p += 1;
                }
                let word = decode_text(&decomp[key_start..p], &encoding);
                p = (p + 1).min(decomp.len());
                raw_entries.push((record_offset, word));
            }
        }
    }

    // 5. Record block header & metadata table (no body decompression!)
    let num_record_blocks = read_num_be(&mut file, num_width)?;
    let _record_num_entries = read_num_be(&mut file, num_width)?;
    let _record_block_info_size = read_num_be(&mut file, num_width)?;
    let _record_block_total_size = read_num_be(&mut file, num_width)?;

    if num_record_blocks > 10_000_000 {
        bail!("Invalid MDict num_record_blocks: {}", num_record_blocks);
    }

    let mut block_pairs = Vec::with_capacity((num_record_blocks as usize).min(65_536));
    for _ in 0..num_record_blocks {
        let comp_size = read_num_be(&mut file, num_width)?;
        let decomp_size = read_num_be(&mut file, num_width)?;
        block_pairs.push((comp_size, decomp_size));
    }

    let mut cur_file_offset = file.stream_position()?;
    let mut cur_decomp_offset = 0u64;
    let mut record_blocks = Vec::with_capacity(block_pairs.len());
    for (comp_size, decomp_size) in block_pairs {
        record_blocks.push(RecordBlockMeta {
            file_offset: cur_file_offset,
            comp_size,
            decomp_size,
            decomp_offset: cur_decomp_offset,
        });
        cur_file_offset = cur_file_offset
            .checked_add(comp_size)
            .ok_or_else(|| anyhow::anyhow!("Record file offset overflow"))?;
        cur_decomp_offset = cur_decomp_offset
            .checked_add(decomp_size)
            .ok_or_else(|| anyhow::anyhow!("Record decompressed offset overflow"))?;
    }

    // Compute exact record lengths from sorted unique offsets so shared offsets
    // (multiple keys pointing to one record) and out-of-order key tables still get full lengths.
    let total_decomp_size = cur_decomp_offset;
    let mut unique_offsets: Vec<u64> = raw_entries.iter().map(|(off, _)| *off).collect();
    unique_offsets.sort_unstable();
    unique_offsets.dedup();

    let mut entries = Vec::with_capacity(raw_entries.len());
    for (offset, key) in raw_entries {
        let next_offset = match unique_offsets.binary_search(&offset) {
            Ok(idx) => unique_offsets
                .get(idx + 1)
                .copied()
                .unwrap_or(total_decomp_size),
            Err(_) => total_decomp_size,
        };
        let length = next_offset.saturating_sub(offset);
        entries.push(IndexedKeyEntry {
            key,
            offset,
            length,
        });
    }

    Ok(ParsedMdictIndex {
        header,
        entries,
        record_blocks,
    })
}

/// On-demand read of a single record slice from `.mdx` or `.mdd` by seeking directly to the
/// compressed record block(s) containing `[record_offset, record_offset + record_length)`.
pub fn read_record_bytes(
    path: &Path,
    record_blocks: &[RecordBlockMeta],
    record_offset: u64,
    record_length: u64,
) -> Result<Vec<u8>> {
    if record_length == 0 || record_blocks.is_empty() {
        return Ok(Vec::new());
    }
    if record_length > MAX_DECOMP_BYTES as u64 {
        bail!("Record length {} exceeds safety limit", record_length);
    }

    // Binary search for the first block where decomp_offset + decomp_size > record_offset
    let mut block_idx = match record_blocks.binary_search_by(|b| {
        if b.decomp_offset + b.decomp_size <= record_offset {
            std::cmp::Ordering::Less
        } else if b.decomp_offset > record_offset {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    }) {
        Ok(i) => i,
        Err(_) => bail!("Record offset {} out of range", record_offset),
    };

    let mut file_opt: Option<File> = None;
    let mut result = Vec::with_capacity((record_length as usize).min(1024 * 1024));
    let mut remaining = record_length as usize;
    let mut current_pos = record_offset;
    let path_buf = path.to_path_buf();

    while remaining > 0 && block_idx < record_blocks.len() {
        let blk = &record_blocks[block_idx];
        if blk.comp_size > (MAX_DECOMP_BYTES as u64) * 2 {
            bail!("Record compressed block size {} exceeds safety limit", blk.comp_size);
        }

        let cache_key = (path_buf.clone(), blk.file_offset);
        let decomp = if let Some(cached) = BLOCK_CACHE
            .lock()
            .ok()
            .and_then(|mut c| c.get(&cache_key))
        {
            cached
        } else {
            let file = match file_opt.as_mut() {
                Some(f) => f,
                None => {
                    let f = File::open(path)
                        .with_context(|| format!("Cannot open {}", path.display()))?;
                    file_opt.insert(f)
                }
            };
            file.seek(SeekFrom::Start(blk.file_offset))?;
            let mut comp_buf = vec![0u8; blk.comp_size as usize];
            file.read_exact(&mut comp_buf)?;
            let decoded = Arc::new(decompress_block(&comp_buf, blk.decomp_size as usize)?);
            if let Ok(mut c) = BLOCK_CACHE.lock() {
                c.insert(cache_key, Arc::clone(&decoded));
            }
            decoded
        };

        let local_start = (current_pos - blk.decomp_offset) as usize;
        if local_start >= decomp.len() {
            break;
        }
        let avail = decomp.len() - local_start;
        let take = avail.min(remaining);
        result.extend_from_slice(&decomp[local_start..local_start + take]);
        remaining -= take;
        current_pos += take as u64;
        block_idx += 1;
    }

    Ok(result)
}

/// Read an HTML definition from an `.mdx` file and decode its text encoding.
pub fn read_mdx_entry_html(
    path: &Path,
    record_blocks: &[RecordBlockMeta],
    encoding: &str,
    record_offset: u64,
    record_length: u64,
) -> Result<String> {
    let bytes = read_record_bytes(path, record_blocks, record_offset, record_length)?;
    let text = decode_text(&bytes, encoding);
    Ok(text.trim_end_matches('\0').to_string())
}

/// Detect `@@@LINK=<target>` redirect entries used widely across MDict dictionaries.
pub fn extract_mdx_link_target(html: &str) -> Option<String> {
    let trimmed = html.trim();
    if let Some(rest) = trimmed.strip_prefix("@@@LINK=") {
        let target = rest.trim();
        if !target.is_empty() {
            return Some(target.to_string());
        }
    }
    None
}

pub fn mdd_protocol_base(dict_id: i64) -> String {
    #[cfg(windows)]
    {
        format!("http://mdd.localhost/{}/", dict_id)
    }
    #[cfg(not(windows))]
    {
        format!("mdd://localhost/{}/", dict_id)
    }
}

/// Rewrite relative asset URLs, `sound://` links, and `entry://` links inside MDX HTML so
/// they stream cleanly from our custom `mdd` protocol.
pub fn rewrite_mdx_html(raw_html: &str, dict_id: i64) -> String {
    let base = mdd_protocol_base(dict_id);

    // 1. Rewrite sound:// links -> clickable data-lex-sound attribute (href) or direct mdd URL (src)
    let html = RE_SOUND.replace_all(raw_html, |caps: &regex::Captures| {
        let clean = caps[1].trim_start_matches(['/', '\\']).replace('\\', "/");
        format!(
            r#"href="javascript:void(0)" data-lex-sound="{}{}""#,
            base,
            escape_html_attr(&clean)
        )
    });
    let html = RE_SOUND_SRC.replace_all(&html, |caps: &regex::Captures| {
        let clean = caps[1].trim_start_matches(['/', '\\']).replace('\\', "/");
        format!(r#"src="{}{}""#, base, escape_html_attr(&clean))
    });

    // 2. Rewrite entry:// links -> clickable data-lex-entry attribute (percent-decoded & escaped)
    let html = RE_ENTRY.replace_all(&html, |caps: &regex::Captures| {
        let decoded = percent_decode_str(caps[1].trim()).decode_utf8_lossy();
        let word = decoded.trim();
        format!(
            r#"href="javascript:void(0)" data-lex-entry="{}""#,
            escape_html_attr(word)
        )
    });

    // 3. Rewrite relative src="..." / href="..." (excluding http/https/data/javascript/mdd/#)
    let html = RE_ASSET.replace_all(&html, |caps: &regex::Captures| {
        let attr = &caps[1];
        let val = caps[2].trim();
        let lower = val.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("data:")
            || lower.starts_with("javascript:")
            || lower.starts_with("mdd://")
            || lower.starts_with('#')
            || lower.starts_with("mailto:")
        {
            return caps[0].to_string();
        }
        let without_file = if lower.starts_with("file://") {
            &val["file://".len()..]
        } else {
            val
        };
        let cleaned = without_file
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/");
        format!(r#"{}="{}{}""#, attr, base, escape_html_attr(&cleaned))
    });

    // 4. Rewrite relative CSS url(...) references inside inline styles / <style> blocks
    let html = RE_CSS_URL.replace_all(&html, |caps: &regex::Captures| {
        let quote = &caps[1];
        let val = caps[2].trim();
        let lower = val.to_ascii_lowercase();
        if val.is_empty()
            || lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("data:")
            || lower.starts_with("mdd://")
            || lower.starts_with('#')
        {
            return caps[0].to_string();
        }
        let without_file = if lower.starts_with("file://") {
            &val["file://".len()..]
        } else {
            val
        };
        let cleaned = without_file
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/");
        let q = if quote.is_empty() { "\"" } else { quote };
        format!("url({}{}{}{})", q, base, escape_html_attr(&cleaned), q)
    });

    html.into_owned()
}

/// Helper to build a valid synthetic MDict v2.0 file (for testing).
#[cfg(test)]
pub fn build_synthetic_mdict_v2(
    title: &str,
    is_mdd: bool,
    items: &[(&str, &[u8])],
) -> Result<Vec<u8>> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    let mut out = Vec::new();

    // 1. Header XML (UTF-16LE)
    let enc = if is_mdd { "UTF-16" } else { "UTF-8" };
    let xml = format!(
        r#"<Dictionary GeneratedByEngineVersion="2.0" Encrypted="0" Encoding="{}" Title="{}" Description="Synthetic Test Dict"/>{}"#,
        enc, title, "\0"
    );
    let header_bytes: Vec<u8> = xml.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    out.extend_from_slice(&(header_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(&header_bytes);
    out.extend_from_slice(&0u32.to_be_bytes()); // adler32 placeholder

    // Build uncompressed record payload + key entries
    let mut record_payload = Vec::new();
    let mut key_block_plain = Vec::new();
    for (k, v) in items {
        let offset = record_payload.len() as u64;
        record_payload.extend_from_slice(v);
        key_block_plain.extend_from_slice(&offset.to_be_bytes());
        if is_mdd {
            for u in k.encode_utf16() {
                key_block_plain.extend_from_slice(&u.to_le_bytes());
            }
            key_block_plain.extend_from_slice(&[0u8, 0u8]);
        } else {
            key_block_plain.extend_from_slice(k.as_bytes());
            key_block_plain.push(0);
        }
    }

    let compress_zlib = |data: &[u8]| -> Result<Vec<u8>> {
        let mut block = Vec::new();
        block.extend_from_slice(&2u32.to_le_bytes()); // zlib type 2
        block.extend_from_slice(&0u32.to_le_bytes()); // checksum placeholder
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data)?;
        block.extend_from_slice(&enc.finish()?);
        Ok(block)
    };

    let key_block_comp = compress_zlib(&key_block_plain)?;

    // Build key block info plain
    let first_word = items.first().map(|x| x.0).unwrap_or("");
    let last_word = items.last().map(|x| x.0).unwrap_or("");
    let mut kbi_plain = Vec::new();
    kbi_plain.extend_from_slice(&(items.len() as u64).to_be_bytes());
    let write_kbi_word = |buf: &mut Vec<u8>, w: &str| {
        if is_mdd {
            let units: Vec<u16> = w.encode_utf16().collect();
            buf.extend_from_slice(&(units.len() as u16).to_be_bytes());
            for u in units {
                buf.extend_from_slice(&u.to_le_bytes());
            }
            buf.extend_from_slice(&[0u8, 0u8]);
        } else {
            buf.extend_from_slice(&(w.len() as u16).to_be_bytes());
            buf.extend_from_slice(w.as_bytes());
            buf.push(0);
        }
    };
    write_kbi_word(&mut kbi_plain, first_word);
    write_kbi_word(&mut kbi_plain, last_word);
    kbi_plain.extend_from_slice(&(key_block_comp.len() as u64).to_be_bytes());
    kbi_plain.extend_from_slice(&(key_block_plain.len() as u64).to_be_bytes());

    let kbi_comp = compress_zlib(&kbi_plain)?;

    // 2. Key header (5 * u64 + u32 checksum)
    out.extend_from_slice(&1u64.to_be_bytes()); // num_key_blocks
    out.extend_from_slice(&(items.len() as u64).to_be_bytes());
    out.extend_from_slice(&(kbi_plain.len() as u64).to_be_bytes());
    out.extend_from_slice(&(kbi_comp.len() as u64).to_be_bytes());
    out.extend_from_slice(&(key_block_comp.len() as u64).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());

    // 3. Key block info + key block
    out.extend_from_slice(&kbi_comp);
    out.extend_from_slice(&key_block_comp);

    // 4. Record section
    let rec_block_comp = compress_zlib(&record_payload)?;
    out.extend_from_slice(&1u64.to_be_bytes()); // num_record_blocks
    out.extend_from_slice(&(items.len() as u64).to_be_bytes());
    out.extend_from_slice(&16u64.to_be_bytes()); // record_block_info_size
    out.extend_from_slice(&(rec_block_comp.len() as u64).to_be_bytes());
    out.extend_from_slice(&(rec_block_comp.len() as u64).to_be_bytes());
    out.extend_from_slice(&(record_payload.len() as u64).to_be_bytes());
    out.extend_from_slice(&rec_block_comp);

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_parse_and_read_synthetic_mdx_and_mdd() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_mdx_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);

        // Synthetic MDX
        let mdx_path = dir.join("sample.mdx");
        let mdx_bytes = build_synthetic_mdict_v2(
            "Sample Oxford",
            false,
            &[
                ("ephemeral", b"<div class='def'><img src='/icon.png'/><a href='sound://us/ephemeral.mp3'>US</a> Lasting a short time.</div>\0"),
                ("fleeting", b"@@@LINK=ephemeral\0"),
            ],
        )?;
        fs::write(&mdx_path, mdx_bytes)?;

        let parsed = parse_mdict_index(&mdx_path, false)?;
        assert_eq!(parsed.header.title, "Sample Oxford");
        assert_eq!(parsed.entries.len(), 2);

        let e0 = &parsed.entries[0];
        assert_eq!(e0.key, "ephemeral");
        let html = read_mdx_entry_html(&mdx_path, &parsed.record_blocks, &parsed.header.encoding, e0.offset, e0.length)?;
        assert!(html.contains("Lasting a short time."));

        let rewritten = rewrite_mdx_html(&html, 42);
        let expected_base = mdd_protocol_base(42);
        assert!(rewritten.contains(&format!("{}icon.png", expected_base)));
        assert!(rewritten.contains(&format!(r#"data-lex-sound="{}us/ephemeral.mp3""#, expected_base)));

        let e1 = &parsed.entries[1];
        let link_html = read_mdx_entry_html(&mdx_path, &parsed.record_blocks, &parsed.header.encoding, e1.offset, e1.length)?;
        assert_eq!(extract_mdx_link_target(&link_html).as_deref(), Some("ephemeral"));

        // Synthetic MDD
        let mdd_path = dir.join("sample.mdd");
        let fake_png = b"\x89PNG\r\n\x1a\nTEST";
        let mdd_bytes = build_synthetic_mdict_v2(
            "Sample MDD",
            true,
            &[(r"\icon.png", fake_png)],
        )?;
        fs::write(&mdd_path, mdd_bytes)?;

        let mdd_parsed = parse_mdict_index(&mdd_path, true)?;
        assert_eq!(mdd_parsed.entries.len(), 1);
        assert_eq!(mdd_parsed.entries[0].key, r"\icon.png");
        let res = read_record_bytes(&mdd_path, &mdd_parsed.record_blocks, mdd_parsed.entries[0].offset, mdd_parsed.entries[0].length)?;
        assert_eq!(res, fake_png);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_entry_rewrite_and_xml_attr() {
        let html = r#"<a href='entry://look%20up#top'>look up</a> <a href='entry://a%22b'>q</a>"#;
        let rewritten = rewrite_mdx_html(html, 7);
        assert!(rewritten.contains(r#"data-lex-entry="look up""#));
        assert!(rewritten.contains(r#"data-lex-entry="a&quot;b""#));

        let xml = r#"<Dictionary generatedbyengineversion='2.0' Title="Oxford &amp; Co" Encoding='UTF-8' />"#;
        assert_eq!(extract_xml_attr(xml, "GeneratedByEngineVersion").as_deref(), Some("2.0"));
        assert_eq!(extract_xml_attr(xml, "Title").as_deref(), Some("Oxford & Co"));
        assert_eq!(extract_xml_attr(xml, "Encoding").as_deref(), Some("UTF-8"));
        assert_eq!(extract_xml_attr(xml, "Missing"), None);

        let css_html = r#"<div style="background:url(img/bg.png)"><audio src="sound://uk/a.mp3"></audio><link href="FILE:///style.css"/></div>"#;
        let rew = rewrite_mdx_html(css_html, 9);
        let base = mdd_protocol_base(9);
        assert!(rew.contains(&format!(r#"url("{}img/bg.png")"#, base)));
        assert!(rew.contains(&format!(r#"src="{}uk/a.mp3""#, base)));
        assert!(rew.contains(&format!(r#"href="{}style.css""#, base)));
    }

    #[test]
    fn test_shared_record_offsets_preserve_full_length() -> Result<()> {
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        use std::io::Write;

        let dir = std::env::temp_dir().join(format!("lexbuddy_shared_off_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let mdx_path = dir.join("shared.mdx");

        // Build synthetic MDict v2.0 where "color" and "colour" share the exact same record offset 0
        let mut out = Vec::new();
        let xml = "<Dictionary GeneratedByEngineVersion=\"2.0\" Encrypted=\"0\" Encoding=\"UTF-8\" Title=\"Shared\" Description=\"\"/>\0";
        let header_bytes: Vec<u8> = xml.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        out.extend_from_slice(&(header_bytes.len() as u32).to_be_bytes());
        out.extend_from_slice(&header_bytes);
        out.extend_from_slice(&0u32.to_be_bytes());

        let rec0 = b"<div>shared meaning</div>\0";
        let rec1 = b"<div>second meaning</div>\0";
        let mut record_payload = Vec::new();
        record_payload.extend_from_slice(rec0);
        let off1 = record_payload.len() as u64;
        record_payload.extend_from_slice(rec1);

        let mut key_block_plain = Vec::new();
        for (off, k) in [(0u64, "color"), (0u64, "colour"), (off1, "zebra")] {
            key_block_plain.extend_from_slice(&off.to_be_bytes());
            key_block_plain.extend_from_slice(k.as_bytes());
            key_block_plain.push(0);
        }

        let compress_zlib = |data: &[u8]| -> Result<Vec<u8>> {
            let mut block = Vec::new();
            block.extend_from_slice(&2u32.to_le_bytes());
            block.extend_from_slice(&0u32.to_le_bytes());
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data)?;
            block.extend_from_slice(&enc.finish()?);
            Ok(block)
        };

        let key_block_comp = compress_zlib(&key_block_plain)?;
        let mut kbi_plain = Vec::new();
        kbi_plain.extend_from_slice(&3u64.to_be_bytes());
        for w in ["color", "zebra"] {
            kbi_plain.extend_from_slice(&(w.len() as u16).to_be_bytes());
            kbi_plain.extend_from_slice(w.as_bytes());
            kbi_plain.push(0);
        }
        kbi_plain.extend_from_slice(&(key_block_comp.len() as u64).to_be_bytes());
        kbi_plain.extend_from_slice(&(key_block_plain.len() as u64).to_be_bytes());
        let kbi_comp = compress_zlib(&kbi_plain)?;

        out.extend_from_slice(&1u64.to_be_bytes());
        out.extend_from_slice(&3u64.to_be_bytes());
        out.extend_from_slice(&(kbi_plain.len() as u64).to_be_bytes());
        out.extend_from_slice(&(kbi_comp.len() as u64).to_be_bytes());
        out.extend_from_slice(&(key_block_comp.len() as u64).to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&kbi_comp);
        out.extend_from_slice(&key_block_comp);

        let rec_block_comp = compress_zlib(&record_payload)?;
        out.extend_from_slice(&1u64.to_be_bytes());
        out.extend_from_slice(&3u64.to_be_bytes());
        out.extend_from_slice(&16u64.to_be_bytes());
        out.extend_from_slice(&(rec_block_comp.len() as u64).to_be_bytes());
        out.extend_from_slice(&(rec_block_comp.len() as u64).to_be_bytes());
        out.extend_from_slice(&(record_payload.len() as u64).to_be_bytes());
        out.extend_from_slice(&rec_block_comp);

        fs::write(&mdx_path, out)?;

        let parsed = parse_mdict_index(&mdx_path, false)?;
        assert_eq!(parsed.entries.len(), 3);
        assert_eq!(parsed.entries[0].length, rec0.len() as u64);
        assert_eq!(parsed.entries[1].length, rec0.len() as u64);
        assert_eq!(parsed.entries[2].length, rec1.len() as u64);

        let html0 = read_mdx_entry_html(
            &mdx_path,
            &parsed.record_blocks,
            &parsed.header.encoding,
            parsed.entries[0].offset,
            parsed.entries[0].length,
        )?;
        let html1 = read_mdx_entry_html(
            &mdx_path,
            &parsed.record_blocks,
            &parsed.header.encoding,
            parsed.entries[1].offset,
            parsed.entries[1].length,
        )?;
        assert_eq!(html0, "<div>shared meaning</div>");
        assert_eq!(html1, "<div>shared meaning</div>");

        clear_block_cache();
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
