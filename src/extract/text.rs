//! 编码探测与解码：BOM 优先 → chardetng 统计 → UTF-8 修正 → lossy。
//! 复用 everytxt/stcore/src/text.rs 的模式。

/// 将字节解码为字符串（尽力而为）。
pub fn decode_bytes(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }

    // BOM
    if data.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&data[3..]).into_owned();
    }
    if data.starts_with(&[0xFF, 0xFE]) {
        return decode_utf16(&data[2..], true);
    }
    if data.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16(&data[2..], false);
    }

    // 优先尝试整体 UTF-8：合法就用，避免 chardetng 在短样本/截断边界上误判
    // （实测：chardetng 会把中文 UTF-8 误判为 Latin-1，产生 è®¤äº‹ 乱码）
    if let Ok(s) = std::str::from_utf8(data) {
        return s.to_string();
    }

    // 非 UTF-8：前 4KB 交给 chardetng 探测编码
    let sample = &data[..data.len().min(4096)];
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(sample, true);
    let guess = detector.guess(None, true);

    let (cow, _replaced) = guess.decode_without_bom_handling(data);
    cow.into_owned()
}

fn decode_utf16(data: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| {
            if little_endian {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_bom() {
        let mut data = vec![0xEF, 0xBB, 0xBF];
        data.extend_from_slice("你好世界".as_bytes());
        assert_eq!(decode_bytes(&data), "你好世界");
    }

    #[test]
    fn plain_utf8() {
        assert_eq!(decode_bytes("hello 中文".as_bytes()), "hello 中文");
    }

    #[test]
    fn utf16_le_bom() {
        let mut data = vec![0xFF, 0xFE];
        for u in "你好".encode_utf16() {
            data.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_bytes(&data), "你好");
    }

    #[test]
    fn long_chinese_utf8_not_misdetected() {
        // 回归：长中文 UTF-8 不能被 chardetng 误判为 Latin-1（曾产出 è®¤äº‹ 乱码）
        let text = "中华人民共和国成立于一九四九年。".repeat(50);
        let decoded = decode_bytes(text.as_bytes());
        assert_eq!(decoded, text);
        assert!(!decoded.contains('è'), "不应出现 Latin-1 乱码: {}", &decoded[..40]);
    }
}
