//! The file: a header that says what the data belongs to and whether it is whole, then the data.

/// First bytes of the file. The last of them counts the versions of the format.
const MAGIC: [u8; 8] = *b"S3DPIPE\x01";
/// Magic, checksum, length of the stamp, length of the data.
const HEADER: usize = 8 + 8 + 4 + 8;
/// Data that is larger is thrown away and collected anew. A cache only grows: it keeps the
/// pipelines of every version of every shader that it has ever seen.
pub const MAX_DATA: usize = 64 << 20;

/// What a cache belongs to: this version of the engine, one graphics card and one driver of it.
/// Another one could not use the data, and some drivers do not check that well.
pub fn stamp(card: &wgpu::AdapterInfo) -> String {
    format!(
        "space3d {}\n{:?} {:04x}:{:04x} {}\n{} {}",
        env!("CARGO_PKG_VERSION"),
        card.backend,
        card.vendor,
        card.device,
        card.name,
        card.driver,
        card.driver_info,
    )
}

/// The file for `data` of what `stamp` names. `None` when it is too large to be kept.
pub fn seal(stamp: &str, data: &[u8]) -> Option<Vec<u8>> {
    if data.len() > MAX_DATA {
        return None;
    }
    let mut file = Vec::with_capacity(HEADER + stamp.len() + data.len());
    file.extend_from_slice(&MAGIC);
    file.extend_from_slice(&[0; 8]);
    file.extend_from_slice(&u32::try_from(stamp.len()).ok()?.to_le_bytes());
    file.extend_from_slice(&(data.len() as u64).to_le_bytes());
    file.extend_from_slice(stamp.as_bytes());
    file.extend_from_slice(data);
    let sum = checksum(&file[16..]);
    file[8..16].copy_from_slice(&sum.to_le_bytes());
    Some(file)
}

/// The data of a `file` that [`seal`] made for the same `stamp`. `None` for every other file:
/// one that was cut off or changed, or that belongs to another card, driver or engine.
pub fn open<'a>(file: &'a [u8], stamp: &str) -> Option<&'a [u8]> {
    let (header, rest) = file.split_at_checked(HEADER)?;
    let sum = u64::from_le_bytes(header[8..16].try_into().ok()?);
    if header[..8] != MAGIC || sum != checksum(&file[16..]) {
        return None;
    }
    let stamp_len = u32::from_le_bytes(header[16..20].try_into().ok()?);
    let data_len = u64::from_le_bytes(header[20..28].try_into().ok()?);
    let (own_stamp, data) = rest.split_at_checked(usize::try_from(stamp_len).ok()?)?;
    let fits = data.len() as u64 == data_len && data.len() <= MAX_DATA;
    (fits && own_stamp == stamp.as_bytes()).then_some(data)
}

/// FNV-1a, 64 bits. It is there to notice damage, not to resist somebody who means harm: who
/// can write into the user's folders does not need a graphics driver for that.
pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |sum, &byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: &str = "space3d 0.1.0\nVulkan 10de:2684 A card\nits driver 1.2";

    fn a_file() -> Vec<u8> {
        seal(STAMP, b"compiled pipelines").unwrap()
    }

    #[test]
    fn a_whole_file_gives_its_data_back() {
        assert_eq!(open(&a_file(), STAMP), Some(&b"compiled pipelines"[..]));
        assert_eq!(open(&seal(STAMP, b"").unwrap(), STAMP), Some(&b""[..]));
    }

    #[test]
    fn a_cut_or_longer_file_is_no_file() {
        let file = a_file();
        for len in 0..file.len() {
            assert_eq!(open(&file[..len], STAMP), None, "the first {len} bytes");
        }
        assert_eq!(open(&[file, vec![0]].concat(), STAMP), None);
    }

    #[test]
    fn a_changed_file_is_no_file() {
        let file = a_file();
        for i in 0..file.len() {
            for change in [1, 0x80, 0xff] {
                let mut other = file.clone();
                other[i] ^= change;
                assert_eq!(open(&other, STAMP), None, "byte {i} changed by {change:#x}");
            }
        }
    }

    #[test]
    fn a_file_of_another_card_driver_or_engine_is_no_file() {
        for (from, to) in [
            ("0.1.0", "0.1.1"),
            ("Vulkan", "Dx12"),
            ("10de", "1002"),
            ("2684", "2704"),
            ("A card", "Another card"),
            ("its driver", "another driver"),
            ("1.2", "1.3"),
        ] {
            let other = STAMP.replace(from, to);
            assert_ne!(other, STAMP);
            assert_eq!(open(&a_file(), &other), None, "{from} became {to}");
        }
    }

    #[test]
    fn data_that_grew_too_large_is_not_kept() {
        assert!(seal(STAMP, &vec![0; MAX_DATA + 1]).is_none());
    }
}
