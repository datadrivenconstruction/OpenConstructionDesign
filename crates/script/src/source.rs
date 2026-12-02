// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Script text from file bytes: UTF-8 with or without a BOM, UTF-16 with a BOM (what Windows
//! shells and editors write). Every entry point that reads a script file goes through here.

/// Decodes a script file; the error says what is wrong in plain words.
pub fn decode_source(bytes: &[u8]) -> Result<String, String> {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes, "UTF-16 LE"),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes, "UTF-16 BE"),
        _ => {
            let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            String::from_utf8(body.to_vec()).map_err(|e| {
                format!(
                    "the file is not valid UTF-8 (bad byte at offset {}); save it as UTF-8 or UTF-16 with a BOM",
                    e.utf8_error().valid_up_to()
                )
            })
        }
    }
}

fn utf16(b: &[u8], unit: fn([u8; 2]) -> u16, name: &str) -> Result<String, String> {
    if b.len() % 2 != 0 {
        return Err(format!(
            "the file is {name} but has an odd number of bytes: it is cut off"
        ));
    }
    let units = b.chunks_exact(2).map(|c| unit([c[0], c[1]]));
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| format!("the file is {name} but contains a broken character pair"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_bom_and_utf16_all_decode_to_the_same_text() {
        let t = "part('é', 1) -- ü\n";
        assert_eq!(decode_source(t.as_bytes()).unwrap(), t);
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend(t.as_bytes());
        assert_eq!(decode_source(&b).unwrap(), t);
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(t.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode_source(&le).unwrap(), t);
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain(t.encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(decode_source(&be).unwrap(), t);
    }

    #[test]
    fn broken_files_are_named() {
        assert!(decode_source(&[b'a', 0xFF, b'b'])
            .unwrap_err()
            .contains("not valid UTF-8"));
        assert!(decode_source(&[0xFF, 0xFE, 0x61])
            .unwrap_err()
            .contains("odd number"));
        assert!(decode_source(&[0xFF, 0xFE, 0x00, 0xD8])
            .unwrap_err()
            .contains("broken"));
    }
}
