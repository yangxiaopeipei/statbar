use miniz_oxide::inflate::decompress_to_vec_with_limit;

pub const MAX_EXE_BYTES: usize = 64 * 1024 * 1024;

const SIG_EOCD: u32 = 0x0605_4b50;
const SIG_CENTRAL_DIR: u32 = 0x0201_4b50;
const SIG_LOCAL_HEADER: u32 = 0x0403_4b50;
const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;
const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;

fn read_u16(data: &[u8], off: usize) -> Option<u16> {
    let b: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(b))
}

fn read_u32(data: &[u8], off: usize) -> Option<u32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn is_safe_root_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains(':')
        && !name.contains('\0')
}

pub fn validate_windows_x64_pe(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return Err("解压出的程序文件无效".into());
    }
    let pe_off = read_u32(bytes, 0x3C).ok_or("解压出的程序文件已损坏")? as usize;
    let pe_sig = bytes.get(pe_off..pe_off + 4).ok_or("解压出的程序文件已损坏")?;
    if pe_sig != b"PE\0\0" {
        return Err("解压出的程序文件格式无效".into());
    }
    let machine = read_u16(bytes, pe_off + 4).ok_or("解压出的程序文件已损坏")?;
    if machine != IMAGE_FILE_MACHINE_AMD64 {
        return Err("安装包与当前系统不匹配（需要 64 位 Windows 程序）".into());
    }
    Ok(())
}

/// Extracts an exact top-level file (e.g. `StatBar.exe`) from a portable ZIP archive,
/// verifying compression method, size limit, CRC-32, and x64 PE signature.
pub fn extract_portable_exe(zip_bytes: &[u8], target_name: &str) -> Result<Vec<u8>, String> {
    if zip_bytes.len() < 22 {
        return Err("安装包已损坏或格式无效".into());
    }
    let search_start = zip_bytes.len().saturating_sub(22 + 65535);
    let mut eocd_off = None;
    for off in (search_start..=zip_bytes.len() - 22).rev() {
        if read_u32(zip_bytes, off) == Some(SIG_EOCD) {
            let comment_len = read_u16(zip_bytes, off + 20).unwrap_or(0) as usize;
            if off + 22 + comment_len == zip_bytes.len() {
                eocd_off = Some(off);
                break;
            }
        }
    }
    let eocd = eocd_off.ok_or("安装包已损坏或格式无效")?;
    let disk_no = read_u16(zip_bytes, eocd + 4).ok_or("安装包已损坏")?;
    let cd_disk = read_u16(zip_bytes, eocd + 6).ok_or("安装包已损坏")?;
    if disk_no != 0 || cd_disk != 0 {
        return Err("不支持分卷压缩包".into());
    }
    let entry_count = read_u16(zip_bytes, eocd + 10).ok_or("安装包已损坏")? as usize;
    let cd_size = read_u32(zip_bytes, eocd + 12).ok_or("安装包已损坏")? as usize;
    let cd_offset = read_u32(zip_bytes, eocd + 16).ok_or("安装包已损坏")? as usize;
    if cd_offset == 0xFFFF_FFFF || cd_size == 0xFFFF_FFFF || entry_count == 0xFFFF {
        return Err("不支持此格式的压缩包".into());
    }
    let cd_end = cd_offset.checked_add(cd_size).ok_or("安装包已损坏")?;
    if cd_end > eocd {
        return Err("安装包已损坏".into());
    }

    struct MatchedEntry {
        method: u16,
        crc32: u32,
        comp_size: usize,
        uncomp_size: usize,
        local_offset: usize,
    }

    let mut matched: Option<MatchedEntry> = None;
    let mut pos = cd_offset;
    for _ in 0..entry_count {
        if pos + 46 > cd_end || read_u32(zip_bytes, pos) != Some(SIG_CENTRAL_DIR) {
            return Err("安装包已损坏".into());
        }
        let flags = read_u16(zip_bytes, pos + 8).ok_or("安装包已损坏")?;
        let method = read_u16(zip_bytes, pos + 10).ok_or("安装包已损坏")?;
        let crc32 = read_u32(zip_bytes, pos + 16).ok_or("安装包已损坏")?;
        let comp_size = read_u32(zip_bytes, pos + 20).ok_or("安装包已损坏")? as usize;
        let uncomp_size = read_u32(zip_bytes, pos + 24).ok_or("安装包已损坏")? as usize;
        let name_len = read_u16(zip_bytes, pos + 28).ok_or("安装包已损坏")? as usize;
        let extra_len = read_u16(zip_bytes, pos + 30).ok_or("安装包已损坏")? as usize;
        let comment_len = read_u16(zip_bytes, pos + 32).ok_or("安装包已损坏")? as usize;
        let local_offset = read_u32(zip_bytes, pos + 42).ok_or("安装包已损坏")? as usize;

        let name_start = pos + 46;
        let name_end = name_start.checked_add(name_len).ok_or("安装包已损坏")?;
        let next_pos = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or("安装包已损坏")?;
        if next_pos > cd_end {
            return Err("安装包已损坏".into());
        }
        let name = std::str::from_utf8(&zip_bytes[name_start..name_end])
            .map_err(|_| "安装包文件名无效")?;
        if is_safe_root_filename(name) && name.eq_ignore_ascii_case(target_name) {
            if (flags & 0x0001) != 0 {
                return Err("不支持加密的压缩包".into());
            }
            if matched.is_some() {
                return Err(format!("安装包内包含重复的 {target_name}"));
            }
            matched = Some(MatchedEntry {
                method,
                crc32,
                comp_size,
                uncomp_size,
                local_offset,
            });
        }
        pos = next_pos;
    }

    let entry = matched.ok_or_else(|| format!("安装包中未找到 {target_name}"))?;
    if entry.uncomp_size == 0 || entry.uncomp_size > MAX_EXE_BYTES {
        return Err("程序文件体积超出限制".into());
    }
    if entry.local_offset + 30 > cd_offset
        || read_u32(zip_bytes, entry.local_offset) != Some(SIG_LOCAL_HEADER)
    {
        return Err("安装包已损坏".into());
    }
    let local_method = read_u16(zip_bytes, entry.local_offset + 8).ok_or("安装包已损坏")?;
    if local_method != entry.method {
        return Err("安装包已损坏".into());
    }
    let local_name_len =
        read_u16(zip_bytes, entry.local_offset + 26).ok_or("安装包已损坏")? as usize;
    let local_extra_len =
        read_u16(zip_bytes, entry.local_offset + 28).ok_or("安装包已损坏")? as usize;
    let data_start = entry
        .local_offset
        .checked_add(30)
        .and_then(|v| v.checked_add(local_name_len))
        .and_then(|v| v.checked_add(local_extra_len))
        .ok_or("安装包已损坏")?;
    let data_end = data_start
        .checked_add(entry.comp_size)
        .ok_or("安装包已损坏")?;
    if data_end > cd_offset {
        return Err("安装包已损坏".into());
    }
    let compressed = &zip_bytes[data_start..data_end];

    let output = match entry.method {
        METHOD_STORED => {
            if compressed.len() != entry.uncomp_size {
                return Err("安装包已损坏".into());
            }
            compressed.to_vec()
        }
        METHOD_DEFLATE => decompress_to_vec_with_limit(compressed, MAX_EXE_BYTES)
            .map_err(|_| format!("解压 {target_name} 失败"))?,
        _ => return Err("不支持的压缩格式".into()),
    };

    if output.len() != entry.uncomp_size {
        return Err("安装包内容校验失败，文件可能已损坏".into());
    }
    if crc32_ieee(&output) != entry.crc32 {
        return Err("安装包内容校验失败，文件可能已损坏".into());
    }
    validate_windows_x64_pe(&output)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_x64_pe(extra_len: usize) -> Vec<u8> {
        let mut buf = vec![0u8; 0x80 + extra_len];
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3C..0x40].copy_from_slice(&(0x40u32).to_le_bytes());
        buf[0x40..0x44].copy_from_slice(b"PE\0\0");
        buf[0x44..0x46].copy_from_slice(&IMAGE_FILE_MACHINE_AMD64.to_le_bytes());
        for (i, b) in buf[0x80..].iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        buf
    }

    fn build_zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, raw, method) in entries {
            let local_off = out.len() as u32;
            let crc = crc32_ieee(raw);
            let payload = match method {
                METHOD_STORED => raw.to_vec(),
                METHOD_DEFLATE => miniz_oxide::deflate::compress_to_vec(raw, 6),
                _ => panic!("unsupported test method"),
            };
            let name_bytes = name.as_bytes();
            out.extend_from_slice(&SIG_LOCAL_HEADER.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&payload);

            cd.extend_from_slice(&SIG_CENTRAL_DIR.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }
        let cd_off = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);

        out.extend_from_slice(&SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extracts_stored_and_deflated_portable_exe() {
        let pe = fake_x64_pe(4096);
        let zip_stored = build_zip(&[
            ("README.md", b"hello", METHOD_DEFLATE),
            ("StatBar.exe", &pe, METHOD_STORED),
        ]);
        assert_eq!(extract_portable_exe(&zip_stored, "StatBar.exe").unwrap(), pe);

        let zip_deflate = build_zip(&[
            ("LICENSE", b"MITNC", METHOD_STORED),
            ("statbar.exe", &pe, METHOD_DEFLATE),
        ]);
        assert_eq!(extract_portable_exe(&zip_deflate, "StatBar.exe").unwrap(), pe);

        // Simulate .NET / PowerShell Compress-Archive data-descriptor style (zeroed LFH sizes/crc, flag bit 3 set).
        let mut zip_dd = build_zip(&[("StatBar.exe", &pe, METHOD_DEFLATE)]);
        zip_dd[6..8].copy_from_slice(&0x0008u16.to_le_bytes());
        zip_dd[14..26].fill(0);
        assert_eq!(extract_portable_exe(&zip_dd, "StatBar.exe").unwrap(), pe);
    }

    #[test]
    fn rejects_traversal_duplicates_corrupt_crc_and_bad_pe() {
        let pe = fake_x64_pe(128);
        let traversal = build_zip(&[("../StatBar.exe", &pe, METHOD_STORED)]);
        assert!(extract_portable_exe(&traversal, "StatBar.exe").is_err());

        let nested = build_zip(&[("nested/StatBar.exe", &pe, METHOD_STORED)]);
        assert!(extract_portable_exe(&nested, "StatBar.exe").is_err());

        let dup = build_zip(&[
            ("StatBar.exe", &pe, METHOD_STORED),
            ("statbar.exe", &pe, METHOD_STORED),
        ]);
        assert!(extract_portable_exe(&dup, "StatBar.exe").is_err());

        let non_pe = build_zip(&[("StatBar.exe", b"not a valid pe binary", METHOD_DEFLATE)]);
        assert!(extract_portable_exe(&non_pe, "StatBar.exe").is_err());

        let mut bad_crc = build_zip(&[("StatBar.exe", &pe, METHOD_STORED)]);
        let idx = bad_crc.windows(4).position(|w| w == b"PE\0\0").unwrap();
        bad_crc[idx + 20] ^= 0xFF;
        assert!(extract_portable_exe(&bad_crc, "StatBar.exe").is_err());
    }
}
