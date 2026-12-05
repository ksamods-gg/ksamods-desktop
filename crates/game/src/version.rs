//! The FileVersion of `KSA.dll`, read from its PE version resource without
//! loading it, so it works for the Windows build on Linux too (RFC 0017 step 1).

use std::path::Path;

/// `VS_FIXEDFILEINFO.dwSignature`.
const FIXED_SIGNATURE: [u8; 4] = 0xFEEF_04BD_u32.to_le_bytes();

pub fn read_file_version(dll: &Path) -> Option<String> {
    let bytes = std::fs::read(dll).ok()?;
    file_version_string(&bytes).or_else(|| fixed_file_version(&bytes))
}

/// The `FileVersion` entry of the StringFileInfo block: the key in UTF-16,
/// NUL, padding to 4 bytes, then the value up to its NUL.
fn file_version_string(bytes: &[u8]) -> Option<String> {
    let key: Vec<u8> = "FileVersion\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let at = find(bytes, &key)? + key.len();
    let start = at.next_multiple_of(4);
    let value: Vec<u16> = bytes
        .get(start..)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&u| u != 0)
        .take(64)
        .collect();
    let text = String::from_utf16(&value).ok()?.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The numeric version from `VS_FIXEDFILEINFO`, for a resource without strings.
fn fixed_file_version(bytes: &[u8]) -> Option<String> {
    let at = find(bytes, &FIXED_SIGNATURE)?;
    let word = |i: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(at + i * 4..at + i * 4 + 4)?.try_into().ok()?,
        ))
    };
    if word(1)? != 0x0001_0000 {
        return None;
    }
    let (ms, ls) = (word(2)?, word(3)?);
    Some(format!(
        "{}.{}.{}.{}",
        ms >> 16,
        ms & 0xFFFF,
        ls >> 16,
        ls & 0xFFFF
    ))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn fixed(ms: u32, ls: u32) -> Vec<u8> {
        [0xFEEF_04BD, 0x0001_0000, ms, ls]
            .iter()
            .flat_map(|w: &u32| w.to_le_bytes())
            .collect()
    }

    #[test]
    fn reads_the_string_entry() {
        let mut dll = vec![0u8; 3]; // misalign on purpose
        dll.extend(fixed((2026 << 16) | 11, (25 << 16) | 5949));
        dll.extend(utf16("FileVersion\0"));
        while !dll.len().is_multiple_of(4) {
            dll.push(0);
        }
        dll.extend(utf16("2026.11.25.5949\0"));
        dll.extend(utf16("InternalName\0"));
        assert_eq!(
            file_version_string(&dll).as_deref(),
            Some("2026.11.25.5949")
        );
    }

    #[test]
    fn falls_back_to_the_fixed_block() {
        let mut dll = vec![1u8; 10];
        dll.extend(fixed((2026 << 16) | 8, (3 << 16) | 5117));
        assert_eq!(file_version_string(&dll), None);
        assert_eq!(fixed_file_version(&dll).as_deref(), Some("2026.8.3.5117"));
    }

    #[test]
    fn nothing_in_random_bytes() {
        let junk = vec![7u8; 1000];
        assert_eq!(
            file_version_string(&junk).or_else(|| fixed_file_version(&junk)),
            None
        );
    }
}
