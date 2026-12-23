//! OOXML（docx / xlsx / pptx）文本提取。
//! 纯 zip + quick-xml 流式解析，无需外部 office 库。
//! 移植自 everytxt/stcore/src/extract/ooxml.rs（仅借鉴代码模式，自行重写）。

use std::io::{Cursor, Read};

use anyhow::{anyhow, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use zip::ZipArchive;

const MAX_PART_BYTES: u64 = 50 * 1024 * 1024;
const MAX_PARTS: usize = 2000;

fn push_entity(out: &mut String, r: &quick_xml::events::BytesRef<'_>) {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        out.push(c);
        return;
    }
    match r.as_ref() {
        "amp" => out.push('&'),
        "lt" => out.push('<'),
        "gt" => out.push('>'),
        "quot" => out.push('"'),
        "apos" => out.push('\''),
        _ => {}
    }
}

/// 流式抽取：命中 text_tag 的文本累加；遇 para_tag 结束补换行。
fn extract_runs(xml: &[u8], text_tag: &str, para_tag: &str) -> String {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut out = String::new();
    let mut in_text = 0usize;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                if e.name().as_ref() == text_tag {
                    in_text += 1;
                }
            }
            Ok(Event::End(e)) => {
                let n = e.name();
                if n.as_ref() == text_tag {
                    in_text = in_text.saturating_sub(1);
                } else if n.as_ref() == para_tag && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Ok(Event::Text(t)) => {
                if in_text > 0 {
                    out.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if in_text > 0 {
                    push_entity(&mut out, &r);
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// 解析 xl/sharedStrings.xml：每个 <si> 内的所有 <t> 拼接为一个字符串。
fn shared_strings(xml: &[u8]) -> Vec<String> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_t = false;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                if e.name().as_ref() == "t" {
                    in_t = true;
                }
            }
            Ok(Event::End(e)) => {
                let n = e.name();
                if n.as_ref() == "t" {
                    in_t = false;
                } else if n.as_ref() == "si" {
                    items.push(std::mem::take(&mut cur));
                }
            }
            Ok(Event::Text(t)) => {
                if in_t {
                    cur.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if in_t {
                    push_entity(&mut cur, &r);
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    items
}

/// 解析一个 sheet part。
fn sheet_to_text(xml: &[u8], shared: &[String]) -> String {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut out = String::new();
    let mut buf = Vec::new();
    let mut cur_shared = false;
    let mut cur = String::new();
    let mut in_v = false;
    let mut in_t = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let n = e.name();
                match n.as_ref() {
                    "c" => {
                        cur_shared = false;
                        cur.clear();
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == "t" && a.value.as_ref() == "s" {
                                cur_shared = true;
                            }
                        }
                    }
                    "v" => in_v = true,
                    "t" => in_t = true,
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let n = e.name();
                match n.as_ref() {
                    "v" => in_v = false,
                    "t" => in_t = false,
                    "c" => {
                        let cell = if cur_shared {
                            cur.trim()
                                .parse::<usize>()
                                .ok()
                                .and_then(|i| shared.get(i))
                                .cloned()
                                .unwrap_or_default()
                        } else {
                            cur.clone()
                        };
                        if !cell.is_empty() {
                            if !out.is_empty() && !out.ends_with('\n') && !out.ends_with('\t') {
                                out.push('\t');
                            }
                            out.push_str(cell.trim());
                        }
                    }
                    "row" if !out.ends_with('\n') && !out.is_empty() => {
                        out.push('\n');
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                if in_v || in_t {
                    cur.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if in_v || in_t {
                    push_entity(&mut cur, &r);
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn is_sheet(name: &str) -> bool {
    name.starts_with("xl/worksheets/") && name.ends_with(".xml")
}

fn is_slide(name: &str) -> bool {
    name.starts_with("ppt/slides/slide") && name.ends_with(".xml")
}

fn slide_index(name: &str) -> u32 {
    name.trim_start_matches("ppt/slides/slide")
        .trim_end_matches(".xml")
        .parse()
        .unwrap_or(0)
}

fn open_zip(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>> {
    ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| anyhow!("OOXML zip 打开失败: {}", e))
}

fn read_part(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Option<Vec<u8>>> {
    let mut f = match zip.by_name(name) {
        Ok(f) => f,
        Err(_) => return Ok(None),
    };
    let mut buf = Vec::new();
    f.by_ref().take(MAX_PART_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_PART_BYTES {
        anyhow::bail!("OOXML part 超过大小上限: {}", name);
    }
    Ok(Some(buf))
}

/// 统一入口：按扩展名抽取 OOXML 正文。
pub fn to_text(ext: &str, bytes: &[u8]) -> Result<String> {
    match ext {
        "docx" | "docm" => {
            let mut zip = open_zip(bytes)?;
            let Some(xml) = read_part(&mut zip, "word/document.xml")? else {
                anyhow::bail!("docx 缺少 word/document.xml（加密或非 OOXML）");
            };
            Ok(extract_runs(&xml, "w:t", "w:p"))
        }
        "xlsx" | "xlsm" => {
            let mut zip = open_zip(bytes)?;
            let shared = match read_part(&mut zip, "xl/sharedStrings.xml")? {
                Some(x) => shared_strings(&x),
                None => Vec::new(),
            };
            let mut names: Vec<String> = zip
                .file_names()
                .filter(|n| is_sheet(n))
                .map(|s| s.to_string())
                .collect();
            if names.len() > MAX_PARTS {
                anyhow::bail!("xlsx sheet 数超限");
            }
            names.sort();
            let mut out = String::new();
            for n in names {
                if let Some(xml) = read_part(&mut zip, &n)? {
                    out.push_str(&format!("\n===== {n} =====\n"));
                    out.push_str(&sheet_to_text(&xml, &shared));
                }
            }
            Ok(out)
        }
        "pptx" | "pptm" | "pps" | "ppsx" | "pot" | "potx" => {
            let mut zip = open_zip(bytes)?;
            let mut names: Vec<String> = zip
                .file_names()
                .filter(|n| is_slide(n))
                .map(|s| s.to_string())
                .collect();
            if names.len() > MAX_PARTS {
                anyhow::bail!("pptx slide 数超限");
            }
            names.sort_by_key(|n| slide_index(n));
            let mut out = String::new();
            for n in names {
                if let Some(xml) = read_part(&mut zip, &n)? {
                    out.push_str(&format!("\n===== {n} =====\n"));
                    out.push_str(&extract_runs(&xml, "a:t", "a:p"));
                }
            }
            Ok(out)
        }
        _ => anyhow::bail!("非 OOXML 扩展名: {}", ext),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn build_zip(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut z = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default();
            for (name, body) in parts {
                z.start_file(*name, opts).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf
    }

    #[test]
    fn docx_extracts_runs_and_paragraphs() {
        let xml = r#"<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>
  <w:p><w:r><w:t>第一段</w:t></w:r><w:r><w:t xml:space="preserve"> 续</w:t></w:r></w:p>
  <w:p><w:r><w:t>第二段 &amp; 实体</w:t></w:r></w:p>
</w:body></w:document>"#;
        let zip = build_zip(&[("word/document.xml", xml)]);
        let t = to_text("docx", &zip).unwrap();
        assert!(t.contains("第一段 续"), "run 应拼接: {t}");
        assert!(t.contains("第二段 & 实体"), "实体应解码: {t}");
        let l1 = t.find("第一段").unwrap();
        let l2 = t.find("第二段").unwrap();
        assert!(t[l1..l2].contains('\n'), "段间应有换行: {t:?}");
    }

    #[test]
    fn xlsx_uses_shared_strings_and_inline_values() {
        let shared = r#"<?xml version="1.0"?><sst><si><t>姓名</t></si><si><t>年龄</t></si><si><t>张三</t></si></sst>"#;
        let sheet = r#"<?xml version="1.0"?><worksheet><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
<row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>30</v></c></row>
</sheetData></worksheet>"#;
        let zip = build_zip(&[
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        let t = to_text("xlsx", &zip).unwrap();
        assert!(t.contains("姓名"), "共享串应解出: {t}");
        assert!(t.contains("30"), "数值单元格应解出: {t}");
        assert!(t.contains("姓名\t年龄"), "同行单元格制表符分隔: {t:?}");
    }

    #[test]
    fn pptx_extracts_slide_text_in_order() {
        let s1 = r#"<?xml version="1.0"?><p:sld xmlns:a="x" xmlns:p="y"><p:cSld><a:p><a:r><a:t>封面标题</a:t></a:r></a:p></p:cSld></p:sld>"#;
        let s2 = r#"<?xml version="1.0"?><p:sld xmlns:a="x" xmlns:p="y"><p:cSld><a:p><a:r><a:t>第二页</a:t></a:r></a:p></p:cSld></p:sld>"#;
        let zip = build_zip(&[("ppt/slides/slide2.xml", s2), ("ppt/slides/slide1.xml", s1)]);
        let t = to_text("pptx", &zip).unwrap();
        let i1 = t.find("封面标题").unwrap();
        let i2 = t.find("第二页").unwrap();
        assert!(i1 < i2, "slide 应按序号而非字典序: {t}");
    }

    #[test]
    fn missing_document_part_is_error() {
        let zip = build_zip(&[("docProps/app.xml", "<x/>")]);
        assert!(to_text("docx", &zip).is_err());
    }

    #[test]
    fn corrupt_ooxml_is_error() {
        assert!(to_text("docx", b"not a zip at all").is_err());
    }
}
