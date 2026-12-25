//! Safe pure-Rust LZO1X decompressor for legacy MDict blocks (compression type 1).

use anyhow::{bail, Result};

pub fn decompress_lzo1x(input: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len.min(16 * 1024 * 1024));
    let mut ip = 0usize;
    let len = input.len();

    if len == 0 {
        return Ok(out);
    }

    let mut t: usize;
    let mut first_literal_run = false;

    if input[ip] > 17 {
        t = (input[ip] as usize) - 17;
        ip += 1;
        if t < 4 {
            // match_next
            if ip + t > len {
                bail!("LZO1X truncated initial literal");
            }
            out.extend_from_slice(&input[ip..ip + t]);
            ip += t;
            if ip >= len {
                return Ok(out);
            }
            t = input[ip] as usize;
            ip += 1;
        } else {
            if ip + t > len {
                bail!("LZO1X truncated initial literal run");
            }
            out.extend_from_slice(&input[ip..ip + t]);
            ip += t;
            first_literal_run = true;
            if ip >= len {
                return Ok(out);
            }
            t = input[ip] as usize;
            ip += 1;
        }
    } else {
        t = input[ip] as usize;
        ip += 1;
    }

    loop {
        if !first_literal_run {
            if t < 16 {
                if t == 0 {
                    while ip < len && input[ip] == 0 {
                        t += 255;
                        ip += 1;
                    }
                    if ip >= len {
                        bail!("LZO1X truncated zero literal count");
                    }
                    t += 15 + input[ip] as usize;
                    ip += 1;
                }
                let lit_len = t + 3;
                if ip + lit_len > len {
                    bail!("LZO1X truncated literal copy");
                }
                out.extend_from_slice(&input[ip..ip + lit_len]);
                ip += lit_len;
                if ip >= len {
                    break;
                }
                t = input[ip] as usize;
                ip += 1;
                if t < 16 {
                    // match M1
                    if ip >= len {
                        bail!("LZO1X truncated M1 offset");
                    }
                    let m_off = 1 + 0x0800 + (t >> 2) + ((input[ip] as usize) << 2);
                    ip += 1;
                    copy_match(&mut out, m_off, 3)?;
                    let next_lit = t & 3;
                    if next_lit > 0 {
                        if ip + next_lit > len {
                            bail!("LZO1X truncated post-M1 literal");
                        }
                        out.extend_from_slice(&input[ip..ip + next_lit]);
                        ip += next_lit;
                    }
                    if ip >= len {
                        break;
                    }
                    t = input[ip] as usize;
                    ip += 1;
                    continue;
                }
            }
        } else {
            first_literal_run = false;
            if t < 16 {
                if ip >= len {
                    bail!("LZO1X truncated first M1 offset");
                }
                let m_off = 1 + 0x0800 + (t >> 2) + ((input[ip] as usize) << 2);
                ip += 1;
                copy_match(&mut out, m_off, 3)?;
                let next_lit = t & 3;
                if next_lit > 0 {
                    if ip + next_lit > len {
                        bail!("LZO1X truncated first post-M1 literal");
                    }
                    out.extend_from_slice(&input[ip..ip + next_lit]);
                    ip += next_lit;
                }
                if ip >= len {
                    break;
                }
                t = input[ip] as usize;
                ip += 1;
                continue;
            }
        }

        // Match loop
        loop {
            let (m_off, m_len, state_lit): (usize, usize, usize);
            if t >= 64 {
                if ip >= len {
                    bail!("LZO1X truncated M2 match");
                }
                m_off = 1 + ((t >> 2) & 7) + ((input[ip] as usize) << 3);
                ip += 1;
                m_len = (t >> 5) - 1 + 2;
                state_lit = t & 3;
            } else if t >= 32 {
                let mut ml = t & 31;
                if ml == 0 {
                    while ip < len && input[ip] == 0 {
                        ml += 255;
                        ip += 1;
                    }
                    if ip >= len {
                        bail!("LZO1X truncated M3 length");
                    }
                    ml += 31 + input[ip] as usize;
                    ip += 1;
                }
                if ip + 1 >= len {
                    bail!("LZO1X truncated M3 offset");
                }
                let b0 = input[ip] as usize;
                let b1 = input[ip + 1] as usize;
                ip += 2;
                m_off = 1 + (b0 >> 2) + (b1 << 6);
                m_len = ml + 2;
                state_lit = b0 & 3;
            } else if t >= 16 {
                let mut m_pos = (t & 8) << 11;
                let mut ml = t & 7;
                if ml == 0 {
                    while ip < len && input[ip] == 0 {
                        ml += 255;
                        ip += 1;
                    }
                    if ip >= len {
                        bail!("LZO1X truncated M4 length");
                    }
                    ml += 7 + input[ip] as usize;
                    ip += 1;
                }
                if ip + 1 >= len {
                    bail!("LZO1X truncated M4 offset");
                }
                let b0 = input[ip] as usize;
                let b1 = input[ip + 1] as usize;
                ip += 2;
                m_pos += (b0 >> 2) + (b1 << 6);
                if m_pos == 0 {
                    // End of compressed stream marker
                    return Ok(out);
                }
                m_off = m_pos + 0x4000;
                m_len = ml + 2;
                state_lit = b0 & 3;
            } else {
                if ip >= len {
                    bail!("LZO1X truncated M1 match");
                }
                m_off = 1 + (t >> 2) + ((input[ip] as usize) << 2);
                ip += 1;
                m_len = 2;
                state_lit = t & 3;
            }

            copy_match(&mut out, m_off, m_len)?;

            if state_lit > 0 {
                if ip + state_lit > len {
                    bail!("LZO1X truncated trailing literal");
                }
                out.extend_from_slice(&input[ip..ip + state_lit]);
                ip += state_lit;
                if ip >= len {
                    return Ok(out);
                }
                t = input[ip] as usize;
                ip += 1;
                continue;
            }

            if ip >= len {
                return Ok(out);
            }
            t = input[ip] as usize;
            ip += 1;
            break;
        }
    }

    Ok(out)
}

fn copy_match(out: &mut Vec<u8>, offset: usize, length: usize) -> Result<()> {
    if offset == 0 || offset > out.len() {
        bail!("LZO1X invalid match offset {} (output len {})", offset, out.len());
    }
    let start = out.len() - offset;
    for i in 0..length {
        let byte = out[start + i];
        out.push(byte);
    }
    Ok(())
}
