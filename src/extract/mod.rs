pub mod text;
pub mod ooxml;
pub mod pdf;

use crate::config::MAX_TEXT_CHARS;
use anyhow::Result;
use std::path::Path;

/// 提取结果。
#[derive(Debug)]
pub struct ExtractResult {
    pub text: String,
    pub format: &'static str,
}

/// 按扩展名分发提取。
pub fn extract(path: &Path, ext: &str) -> Result<ExtractResult> {
    // 只在需要整文件字节的分支读取；PDF 由 pdf-extract 自行读路径，避免重复读盘
    let (text, format) = if crate::config::is_text_ext(ext) {
        let data = std::fs::read(path)?;
        (text::decode_bytes(&data), "text")
    } else if ext == "pdf" {
        (pdf::extract_pdf(path)?, "pdf")
    } else if crate::config::is_doc_ext(ext) {
        let data = std::fs::read(path)?;
        // 魔术字节嗅探：OOXML 是 zip 容器（PK\x03\x04）。
        // 像 .pot 既是 PPT 模板扩展名又是 gettext 纯文本翻译模板，
        // 非 zip 内容按纯文本解码，避免误送入 OOXML 解析报 invalid Zip archive。
        if data.starts_with(b"PK\x03\x04") {
            (ooxml::to_text(ext, &data)?, "ooxml")
        } else {
            (text::decode_bytes(&data), "text")
        }
    } else {
        anyhow::bail!("不支持的扩展名: {}", ext)
    };

    let text = if text.chars().count() > MAX_TEXT_CHARS {
        text.chars().take(MAX_TEXT_CHARS).collect()
    } else {
        text
    };
    Ok(ExtractResult { text, format })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn dispatch_text() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all("hello 中文".as_bytes()).unwrap();
        let r = extract(&p, "txt").unwrap();
        assert_eq!(r.format, "text");
        assert!(r.text.contains("中文"));
    }

    #[test]
    fn xlsb_not_supported() {
        assert!(!crate::config::is_supported("xlsb"));
        assert!(extract(std::path::Path::new("dummy.xlsb"), "xlsb").is_err());
    }

    #[test]
    fn pot_plain_text_fallback() {
        // gettext .pot 模板是纯文本，不是 OOXML zip
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("messages.pot");
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(b"msgid \"hello\"\nmsgstr \"\"\n").unwrap();
        let r = extract(&p, "pot").unwrap();
        assert_eq!(r.format, "text");
        assert!(r.text.contains("msgid"));
    }

    #[test]
    fn json_not_in_default_but_supported() {
        assert!(!crate::config::is_default_ext("json"));
        assert!(crate::config::is_supported("json"));
        assert!(crate::config::is_default_ext("yaml"));
        assert!(crate::config::is_default_ext("toml"));
    }
}
