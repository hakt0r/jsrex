//! CRC-32 (IEEE 802.3, reflected polynomial `0xEDB88320`). This is a
//! wire-format choice: log records and snapshots carry this checksum so a
//! complete-but-corrupt record is rejected instead of being applied.

const POLYNOMIAL: u32 = 0xEDB8_8320;

const TABLE: [u32; 256] = build_table();

const fn build_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0usize;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 0 {
                value >> 1
            } else {
                POLYNOMIAL ^ (value >> 1)
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut value = 0xFFFF_FFFFu32;
    for byte in bytes {
        let slot = ((value ^ u32::from(*byte)) & 0xFF) as usize;
        value = (value >> 8) ^ TABLE[slot];
    }
    !value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
