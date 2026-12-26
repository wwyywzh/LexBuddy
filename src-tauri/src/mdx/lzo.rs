//! Safe pure-Rust LZO1X decompressor for legacy MDict blocks (compression type 1).
//! Follows the canonical miniLZO `lzo1x_decompress_safe` state machine.

use anyhow::{bail, Result};

const M2_MAX_OFFSET: usize = 0x0800;
const MAX_OUTPUT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    LiteralRun,
    FirstLiteralRun,
    Match,
}

pub fn decompress_lzo1x(input: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let max_out = expected_len.saturating_mul(2).max(4096).min(MAX_OUTPUT_BYTES);
    let mut out = Vec::with_capacity(expected_len.min(16 * 1024 * 1024));
    let mut ip = 0usize;
    let len = input.len();

    if len == 0 {
        return Ok(out);
    }

    let mut t: usize;
    let mut state = State::LiteralRun;

    // Handle initial leading byte according to miniLZO spec:
    // - > 17: emit (b - 17) initial literals.
    //         If (b - 17) < 4, jump directly to match_next -> Match!
    //         Otherwise jump to FirstLiteralRun!
    // - <= 17: enter LiteralRun loop directly.
    if input[ip] > 17 {
        t = (input[ip] as usize) - 17;
        ip += 1;
        if t < 4 {
            copy_literals(input, &mut ip, &mut out, t, max_out)?;
            if ip >= len {
                return Ok(out);
            }
            t = input[ip] as usize;
            ip += 1;
            state = State::Match;
        } else {
            copy_literals(input, &mut ip, &mut out, t, max_out)?;
            if ip >= len {
                return Ok(out);
            }
            t = input[ip] as usize;
            ip += 1;
            state = State::FirstLiteralRun;
        }
    } else {
        t = input[ip] as usize;
        ip += 1;
    }

    loop {
        match state {
            State::LiteralRun => {
                if t >= 16 {
                    state = State::Match;
                    continue;
                }
                if t == 0 {
                    while ip < len && input[ip] == 0 {
                        t = t.checked_add(255).ok_or_else(|| anyhow::anyhow!("LZO1X literal length overflow"))?;
                        ip += 1;
                    }
                    if ip >= len {
                        bail!("LZO1X truncated zero literal count");
                    }
                    t = t
                        .checked_add(15 + input[ip] as usize)
                        .ok_or_else(|| anyhow::anyhow!("LZO1X literal length overflow"))?;
                    ip += 1;
                }
                let lit_len = t
                    .checked_add(3)
                    .ok_or_else(|| anyhow::anyhow!("LZO1X literal length overflow"))?;
                copy_literals(input, &mut ip, &mut out, lit_len, max_out)?;
                if ip >= len {
                    return Ok(out);
                }
                t = input[ip] as usize;
                ip += 1;
                state = State::FirstLiteralRun;
            }
            State::FirstLiteralRun => {
                if t >= 16 {
                    state = State::Match;
                    continue;
                }
                // Special M1 match following a literal run (offset base 1 + 0x0800, length 3)
                if ip >= len {
                    bail!("LZO1X truncated M1 offset after literal run");
                }
                let m_off = 1 + M2_MAX_OFFSET + (t >> 2) + ((input[ip] as usize) << 2);
                ip += 1;
                copy_match(&mut out, m_off, 3, max_out)?;

                let next_lit = t & 3;
                if next_lit > 0 {
                    copy_literals(input, &mut ip, &mut out, next_lit, max_out)?;
                    if ip >= len {
                        return Ok(out);
                    }
                    t = input[ip] as usize;
                    ip += 1;
                    state = State::Match;
                } else {
                    if ip >= len {
                        return Ok(out);
                    }
                    t = input[ip] as usize;
                    ip += 1;
                    state = State::LiteralRun;
                }
            }
            State::Match => {
                let (m_off, m_len, state_lit): (usize, usize, usize);
                if t >= 64 {
                    // M2 match
                    if ip >= len {
                        bail!("LZO1X truncated M2 match");
                    }
                    m_off = 1 + ((t >> 2) & 7) + ((input[ip] as usize) << 3);
                    ip += 1;
                    m_len = (t >> 5) - 1 + 2;
                    state_lit = t & 3;
                } else if t >= 32 {
                    // M3 match
                    let mut ml = t & 31;
                    if ml == 0 {
                        while ip < len && input[ip] == 0 {
                            ml = ml.checked_add(255).ok_or_else(|| anyhow::anyhow!("LZO1X M3 length overflow"))?;
                            ip += 1;
                        }
                        if ip >= len {
                            bail!("LZO1X truncated M3 length");
                        }
                        ml = ml
                            .checked_add(31 + input[ip] as usize)
                            .ok_or_else(|| anyhow::anyhow!("LZO1X M3 length overflow"))?;
                        ip += 1;
                    }
                    if ip + 1 >= len {
                        bail!("LZO1X truncated M3 offset");
                    }
                    let b0 = input[ip] as usize;
                    let b1 = input[ip + 1] as usize;
                    ip += 2;
                    m_off = 1 + (b0 >> 2) + (b1 << 6);
                    m_len = ml
                        .checked_add(2)
                        .ok_or_else(|| anyhow::anyhow!("LZO1X M3 match length overflow"))?;
                    state_lit = b0 & 3;
                } else if t >= 16 {
                    // M4 match (or EOF marker)
                    let mut m_pos = (t & 8) << 11;
                    let mut ml = t & 7;
                    if ml == 0 {
                        while ip < len && input[ip] == 0 {
                            ml = ml.checked_add(255).ok_or_else(|| anyhow::anyhow!("LZO1X M4 length overflow"))?;
                            ip += 1;
                        }
                        if ip >= len {
                            bail!("LZO1X truncated M4 length");
                        }
                        ml = ml
                            .checked_add(7 + input[ip] as usize)
                            .ok_or_else(|| anyhow::anyhow!("LZO1X M4 length overflow"))?;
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
                        // End of compressed stream marker (e.g. 0x11 0x00 0x00)
                        return Ok(out);
                    }
                    m_off = m_pos + 0x4000;
                    m_len = ml
                        .checked_add(2)
                        .ok_or_else(|| anyhow::anyhow!("LZO1X M4 match length overflow"))?;
                    state_lit = b0 & 3;
                } else {
                    // M1 match inside match_next loop (offset base 1, length 2)
                    if ip >= len {
                        bail!("LZO1X truncated M1 match");
                    }
                    m_off = 1 + (t >> 2) + ((input[ip] as usize) << 2);
                    ip += 1;
                    m_len = 2;
                    state_lit = t & 3;
                }

                copy_match(&mut out, m_off, m_len, max_out)?;

                if state_lit > 0 {
                    copy_literals(input, &mut ip, &mut out, state_lit, max_out)?;
                    if ip >= len {
                        return Ok(out);
                    }
                    t = input[ip] as usize;
                    ip += 1;
                    state = State::Match;
                } else {
                    if ip >= len {
                        return Ok(out);
                    }
                    t = input[ip] as usize;
                    ip += 1;
                    state = State::LiteralRun;
                }
            }
        }
    }
}

fn copy_literals(
    input: &[u8],
    ip: &mut usize,
    out: &mut Vec<u8>,
    count: usize,
    max_out: usize,
) -> Result<()> {
    let end = ip
        .checked_add(count)
        .ok_or_else(|| anyhow::anyhow!("LZO1X input index overflow"))?;
    if end > input.len() {
        bail!("LZO1X truncated literal copy");
    }
    if out.len().saturating_add(count) > max_out {
        bail!("LZO1X output exceeds safety limit ({} bytes)", max_out);
    }
    out.extend_from_slice(&input[*ip..end]);
    *ip = end;
    Ok(())
}

fn copy_match(out: &mut Vec<u8>, offset: usize, length: usize, max_out: usize) -> Result<()> {
    if offset == 0 || offset > out.len() {
        bail!("LZO1X invalid match offset {} (output len {})", offset, out.len());
    }
    if out.len().saturating_add(length) > max_out {
        bail!("LZO1X match output exceeds safety limit ({} bytes)", max_out);
    }
    let start = out.len() - offset;
    for i in 0..length {
        let byte = out[start + i];
        out.push(byte);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lzo1x_initial_short_literal_then_m1_match() -> Result<()> {
        // Initial byte 19 => t = 2 (< 4): copy 2 literals "ab", then jump straight to Match!
        // Next byte t = 0x04 (t < 16, state_lit=0, t>>2 = 1), next byte = 0x00:
        //   M1 match: m_off = 1 + 1 + 0 = 2, m_len = 2 => repeats "ab" -> "abab"
        // EOF marker: 0x11, 0x00, 0x00
        let stream = [19, b'a', b'b', 0x04, 0x00, 0x11, 0x00, 0x00];
        let out = decompress_lzo1x(&stream, 4)?;
        assert_eq!(out, b"abab");
        Ok(())
    }

    #[test]
    fn test_lzo1x_overlapping_m3_and_eof() -> Result<()> {
        // Initial byte 21 => t = 4 (>= 4): copy 4 literals "abcd", then FirstLiteralRun
        // M3 match: t = 32 | 5 = 37 (ml = 5 => len = 7), b0 = 0x0C (off_low=3, state_lit=0), b1 = 0x00
        //   m_off = 1 + 3 + 0 = 4 => copies "abcdabc" -> "abcdabcdabc"
        // EOF marker: 0x11, 0x00, 0x00
        let stream = [21, b'a', b'b', b'c', b'd', 37, 0x0C, 0x00, 0x11, 0x00, 0x00];
        let out = decompress_lzo1x(&stream, 11)?;
        assert_eq!(out, b"abcdabcdabc");
        Ok(())
    }

    #[test]
    fn test_lzo1x_m2_match_with_trailing_literal() -> Result<()> {
        // Initial byte 22 => t = 5 literals "Hello"
        // M2 match: t = (3 << 5) | (0 << 2) | 1 = 97 (m_len = 3-1+2 = 4, state_lit = 1), next = 0x00 (m_off = 1)
        //   repeats 'o' 4 times -> "Hellooooo"
        //   trailing 1 literal '!' -> "Hellooooo!"
        // EOF marker: 0x11, 0x00, 0x00
        let stream = [22, b'H', b'e', b'l', b'l', b'o', 97, 0x00, b'!', 0x11, 0x00, 0x00];
        let out = decompress_lzo1x(&stream, 10)?;
        assert_eq!(out, b"Hellooooo!");
        Ok(())
    }

    #[test]
    fn test_lzo1x_extended_literal_run_zero() -> Result<()> {
        // Initial byte 0x00 => extended literal count: next byte 2 => t = 15+2 = 17 => lit_len = 20
        let mut stream = vec![0x00, 2];
        stream.extend_from_slice(b"0123456789abcdefghij");
        stream.extend_from_slice(&[0x11, 0x00, 0x00]);
        let out = decompress_lzo1x(&stream, 20)?;
        assert_eq!(out, b"0123456789abcdefghij");
        Ok(())
    }

    #[test]
    fn test_lzo1x_invalid_offset_errors() {
        // Initial byte 18 => 1 literal 'x', then M1 match with offset 2 (> out.len()=1)
        let stream = [18, b'x', 0x04, 0x00, 0x11, 0x00, 0x00];
        assert!(decompress_lzo1x(&stream, 3).is_err());
    }
}
