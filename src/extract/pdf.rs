//! PDF 文本提取：pdf-extract（纯 Rust，无外部工具，已打补丁修复 ExtGState panic）。
//! 中文 CID 字符可能触发上游 panic，用 catch_unwind 拦住，记为提取失败。

use anyhow::{anyhow, Result};
use std::path::Path;

/// 提取 PDF 文本层并规范化中文字符间的多余空格。
pub fn extract_pdf(path: &Path) -> Result<String> {
    let p = path.to_path_buf();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pdf_extract::extract_text(&p)
    }));

    match result {
        Ok(Ok(text)) => Ok(normalize_cjk_spacing(&text)),
        Ok(Err(e)) => Err(anyhow!("PDF 提取失败: {}", e)),
        Err(_) => Err(anyhow!("PDF 提取 panic（字体/编码异常）")),
    }
}

/// 判断字符是否为 CJK 文字或中文标点（可安全合并其间的字距空格）。
fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{4DBF}'     // CJK 扩展 A
        | '\u{4E00}'..='\u{9FFF}'   // CJK 统一表意文字
        | '\u{3000}'..='\u{303F}'   // CJK 符号与标点
        | '\u{FF00}'..='\u{FFEF}'   // 全角字符
    )
}

/// pdf-extract 会按字距在中文之间插入空格（如「铁 路 投 资」），
/// 导致 trigram 无法匹配连续中文词。合并 CJK 字符之间的空白，
/// 保留英文/数字两侧的空格与原有换行。
fn normalize_cjk_spacing(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' || c == '\u{3000}' {
            let prev = out.chars().rev().find(|&x| x != ' ' && x != '\u{3000}');
            let mut j = i;
            while j < chars.len() && (chars[j] == ' ' || chars[j] == '\u{3000}') {
                j += 1;
            }
            let next = chars.get(j).copied();
            if let (Some(p), Some(n)) = (prev, next) {
                if is_cjk(p) && is_cjk(n) {
                    i = j; // 吞掉整段字距空白
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_cjk_letter_spacing() {
        assert_eq!(normalize_cjk_spacing("铁 路 投 资 系 统"), "铁路投资系统");
        assert_eq!(normalize_cjk_spacing("第 一 步 ： 安 装"), "第一步：安装");
    }

    #[test]
    fn keeps_ascii_spacing_and_newlines() {
        assert_eq!(normalize_cjk_spacing("安装 .net4.6 组件"), "安装 .net4.6 组件");
        assert_eq!(normalize_cjk_spacing("铁 路\n投 资"), "铁路\n投资");
    }
}
