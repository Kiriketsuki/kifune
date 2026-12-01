//! Read one file out of a release archive into memory.
//!
//! The dist 0.34 archives hold `kifune[.exe]`, `LICENSE` and `README.md`.
//! A tarball puts them under one top-level folder, and a zip puts them at
//! its root. These readers find the regular file whose last path part is
//! the wanted name, so both layouts work, and return its bytes. They never use an
//! entry name as a path on disk, so a crafted name cannot escape a dir.

use std::io::Read;

use flate2::read::{DeflateDecoder, MultiGzDecoder};

use crate::error::{Error, Result};

/// The largest file that kifune unpacks. The release exe is about 2 MB.
pub const MAX_UNPACKED: u64 = 64 * 1024 * 1024;

const BLOCK: usize = 512;

fn bad(what: &str) -> Error {
    Error::Config(format!("self-update: the archive is invalid: {what}"))
}

fn missing(name: &str) -> Error {
    Error::Config(format!("self-update: the archive holds no {name}"))
}

/// The last part of an entry name. Both `/` and `\` separate parts.
fn base_name(entry: &str) -> &str {
    entry.rsplit(['/', '\\']).next().unwrap_or(entry)
}

/// Reads `name` out of a `.tar.gz`.
pub fn from_tar_gz(bytes: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut tar = Vec::new();
    MultiGzDecoder::new(bytes)
        .take(MAX_UNPACKED * 2)
        .read_to_end(&mut tar)
        .map_err(|e| bad(&format!("gzip: {e}")))?;
    from_tar(&tar, name)
}

/// Reads `name` out of a tar stream. It follows GNU long names (`L`) and pax
/// `path` records (`x`), and skips every other entry type.
pub fn from_tar(tar: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut pos = 0;
    let mut long_name: Option<String> = None;
    while pos + BLOCK <= tar.len() {
        let header = &tar[pos..pos + BLOCK];
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let size = usize::try_from(octal(&header[124..136])?)
            .map_err(|_| bad("an entry size is too large"))?;
        if size as u64 > MAX_UNPACKED {
            return Err(bad("an entry is larger than 64 MB"));
        }
        let start = pos + BLOCK;
        let end = start
            .checked_add(size)
            .filter(|e| *e <= tar.len())
            .ok_or_else(|| bad("an entry runs past the end"))?;
        let data = &tar[start..end];
        let entry_name = long_name.take().unwrap_or_else(|| header_name(header));
        match header[156] {
            b'L' => long_name = Some(c_string(data)),
            b'x' => long_name = pax_path(data),
            b'0' | 0 if base_name(&entry_name) == name => return Ok(data.to_vec()),
            _ => {}
        }
        pos = start + size.div_ceil(BLOCK) * BLOCK;
    }
    Err(missing(name))
}

/// The ustar name: the prefix field, a `/`, then the name field.
fn header_name(header: &[u8]) -> String {
    let name = c_string(&header[0..100]);
    let ustar = &header[257..262] == b"ustar";
    let prefix = if ustar {
        c_string(&header[345..500])
    } else {
        String::new()
    };
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

fn c_string(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// Parses an octal size field. Base-256 sizes (high bit set) are refused,
/// because they appear only for files over 8 GB.
fn octal(field: &[u8]) -> Result<u64> {
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        return Err(bad("an entry uses a base-256 size"));
    }
    let text = c_string(field);
    let digits = text.trim_matches([' ', '\0']);
    if digits.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(digits, 8).map_err(|_| bad("an entry size is not octal"))
}

/// Reads the `path` record of a pax header: `<len> path=<value>\n`.
fn pax_path(data: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    text.lines().find_map(|line| {
        let (_, record) = line.split_once(' ')?;
        record.strip_prefix("path=").map(str::to_string)
    })
}

fn u16_at(b: &[u8], at: usize) -> Result<u16> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| bad("a zip record is cut short"))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| bad("a zip record is cut short"))
}

const EOCD_SIG: u32 = 0x0605_4b50;
const CDH_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

/// Finds the end of central directory record. A zip comment can follow
/// it, so the search walks back up to 64 KiB from the end.
fn find_eocd(zip: &[u8]) -> Result<usize> {
    let last = zip
        .len()
        .checked_sub(22)
        .ok_or_else(|| bad("too short for a zip"))?;
    let first = last.saturating_sub(65_535);
    (first..=last)
        .rev()
        .find(|&i| u32_at(zip, i).is_ok_and(|s| s == EOCD_SIG))
        .ok_or_else(|| bad("no end of central directory"))
}

/// Reads `name` out of a zip. It supports the stored (0) and deflate (8)
/// methods, takes the sizes from the central directory, and checks the
/// size and the CRC-32 of the result.
pub fn from_zip(zip: &[u8], name: &str) -> Result<Vec<u8>> {
    let eocd = find_eocd(zip)?;
    let count = u16_at(zip, eocd + 10)?;
    let mut pos = u32_at(zip, eocd + 16)? as usize;
    for _ in 0..count {
        if u32_at(zip, pos)? != CDH_SIG {
            return Err(bad("a central directory header is missing"));
        }
        let name_len = u16_at(zip, pos + 28)? as usize;
        let skip = name_len + u16_at(zip, pos + 30)? as usize + u16_at(zip, pos + 32)? as usize;
        let entry_name = zip
            .get(pos + 46..pos + 46 + name_len)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .ok_or_else(|| bad("a zip name is cut short"))?;
        if !entry_name.ends_with(['/', '\\']) && base_name(&entry_name) == name {
            return zip_entry(zip, pos);
        }
        pos += 46 + skip;
    }
    Err(missing(name))
}

/// Unpacks the entry whose central directory header starts at `cdh`.
fn zip_entry(zip: &[u8], cdh: usize) -> Result<Vec<u8>> {
    let method = u16_at(zip, cdh + 10)?;
    let crc = u32_at(zip, cdh + 16)?;
    let packed = u32_at(zip, cdh + 20)?;
    let size = u32_at(zip, cdh + 24)?;
    if packed == u32::MAX || size == u32::MAX {
        return Err(bad("zip64 entries are not supported"));
    }
    if u64::from(size) > MAX_UNPACKED {
        return Err(bad("an entry is larger than 64 MB"));
    }
    let local = u32_at(zip, cdh + 42)? as usize;
    if u32_at(zip, local)? != LFH_SIG {
        return Err(bad("a local file header is missing"));
    }
    let start = local + 30 + u16_at(zip, local + 26)? as usize + u16_at(zip, local + 28)? as usize;
    let data = zip
        .get(start..start + packed as usize)
        .ok_or_else(|| bad("an entry runs past the end"))?;
    let out = match method {
        0 => data.to_vec(),
        8 => {
            let mut out = Vec::with_capacity(size as usize);
            DeflateDecoder::new(data)
                .take(u64::from(size) + 1)
                .read_to_end(&mut out)
                .map_err(|e| bad(&format!("deflate: {e}")))?;
            out
        }
        other => return Err(bad(&format!("zip method {other} is not supported"))),
    };
    if out.len() != size as usize {
        return Err(bad("an entry has the wrong size"));
    }
    let mut check = flate2::Crc::new();
    check.update(&out);
    if check.sum() != crc {
        return Err(bad("an entry has the wrong CRC-32"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tar_header(name: &str, size: usize, kind: u8) -> Vec<u8> {
        let mut h = vec![0u8; BLOCK];
        h[..name.len()].copy_from_slice(name.as_bytes());
        let size = format!("{size:011o}\0");
        h[124..136].copy_from_slice(size.as_bytes());
        h[156] = kind;
        h[257..263].copy_from_slice(b"ustar\0");
        h
    }

    fn tar_entry(out: &mut Vec<u8>, name: &str, data: &[u8], kind: u8) {
        out.extend(tar_header(name, data.len(), kind));
        out.extend(data);
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    }

    #[test]
    fn tar_finds_the_exe_after_pax_and_long_names() {
        let mut tar = Vec::new();
        tar_entry(&mut tar, "pkg/", b"", b'5');
        tar_entry(&mut tar, "pkg/README.md", b"readme", b'0');
        tar_entry(&mut tar, "././@LongLink", b"pkg/very/long/kifune\0", b'L');
        tar_entry(&mut tar, "pkg/trunc", b"long-named", b'0');
        tar_entry(
            &mut tar,
            "PaxHeaders/x",
            b"30 path=pkg/other/kifune2\n",
            b'x',
        );
        tar_entry(&mut tar, "pkg/kifune2-short", b"pax-named", b'0');
        tar.extend([0u8; BLOCK * 2]);
        assert_eq!(from_tar(&tar, "kifune").unwrap(), b"long-named");
        assert_eq!(from_tar(&tar, "kifune2").unwrap(), b"pax-named");
        assert_eq!(from_tar(&tar, "README.md").unwrap(), b"readme");
        assert!(from_tar(&tar, "pkg").is_err(), "a dir is not a file");
        assert!(from_tar(&tar, "LICENSE").is_err());
    }

    #[test]
    fn tar_refuses_a_cut_entry_and_gz_round_trips() {
        let mut tar = Vec::new();
        tar_entry(&mut tar, "../../kifune", b"payload", b'0');
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(from_tar_gz(&gz, "kifune").unwrap(), b"payload");
        let cut = &tar[..BLOCK + 3];
        assert!(from_tar(cut, "kifune").is_err());
        assert!(from_tar_gz(b"not gzip", "kifune").is_err());
    }

    /// Builds a zip with one entry per `(name, data, deflate)` item.
    fn zip_of(items: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, deflate) in items {
            let packed = if *deflate {
                let mut e =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let mut crc = flate2::Crc::new();
            crc.update(data);
            let method: u16 = if *deflate { 8 } else { 0 };
            let offset = out.len() as u32;
            let fields = |sig: u32| {
                let mut h = sig.to_le_bytes().to_vec();
                h.extend([20, 0, 0, 0]);
                h.extend(method.to_le_bytes());
                h.extend([0, 0, 0, 0]);
                h.extend(crc.sum().to_le_bytes());
                h.extend((packed.len() as u32).to_le_bytes());
                h.extend((data.len() as u32).to_le_bytes());
                h.extend((name.len() as u16).to_le_bytes());
                h.extend([0, 0]);
                h
            };
            out.extend(fields(LFH_SIG));
            out.extend(name.as_bytes());
            out.extend(&packed);
            let mut c = CDH_SIG.to_le_bytes().to_vec();
            c.extend([20, 0]);
            c.extend(&fields(0)[4..]);
            c.extend([0u8; 10]);
            c.extend(offset.to_le_bytes());
            c.extend(name.as_bytes());
            central.extend(c);
        }
        let cd_offset = out.len() as u32;
        out.extend(&central);
        out.extend(EOCD_SIG.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend((items.len() as u16).to_le_bytes());
        out.extend((items.len() as u16).to_le_bytes());
        out.extend((central.len() as u32).to_le_bytes());
        out.extend(cd_offset.to_le_bytes());
        out.extend([3, 0, b'a', b'b', b'c']);
        out
    }

    #[test]
    fn zip_reads_stored_and_deflated_entries() {
        let exe = b"MZ fake exe body ".repeat(50);
        let zip = zip_of(&[
            ("pkg\\", b"", false),
            ("pkg\\README.md", b"readme", false),
            ("pkg\\kifune.exe", &exe, true),
        ]);
        assert_eq!(from_zip(&zip, "kifune.exe").unwrap(), exe);
        assert_eq!(from_zip(&zip, "README.md").unwrap(), b"readme");
        assert!(from_zip(&zip, "pkg").is_err());
        assert!(from_zip(&zip, "LICENSE").is_err());
    }

    #[test]
    fn zip_refuses_a_bad_crc_and_garbage() {
        let mut zip = zip_of(&[("kifune.exe", b"abcdef", false)]);
        let data_at = 30 + "kifune.exe".len();
        zip[data_at] = b'X';
        assert!(
            from_zip(&zip, "kifune.exe")
                .unwrap_err()
                .to_string()
                .contains("CRC")
        );
        assert!(from_zip(b"short", "kifune.exe").is_err());
        assert!(from_zip(&[0u8; 100], "kifune.exe").is_err());
    }
}
