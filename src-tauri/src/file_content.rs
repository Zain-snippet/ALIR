use quick_xml::{Reader, events::Event};
use serde::Serialize;
use std::{
    io::{Cursor, Read, Write},
    path::Path,
};
use tauri::ipc::{InvokeBody, Request};
use zip::ZipArchive;

pub const MAX_DOCUMENT_BYTES: usize = 24 * 1024 * 1024;
pub const MAX_EDIT_BYTES: usize = 256 * 1024;
const MAX_EXTRACT_BYTES: usize = 48 * 1024;
const MAX_XML_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Serialize)]
pub struct Extract {
    pub kind: &'static str,
    pub text: String,
}

#[derive(Clone, Copy)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

pub fn decode_text(bytes: &[u8]) -> Option<(String, Encoding)> {
    let (text, encoding) = if let Some(body) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        (
            std::str::from_utf8(body).ok()?.to_owned(),
            Encoding::Utf8Bom,
        )
    } else if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
        let little = bytes[0] == 255;
        let words = bytes[2..].as_chunks::<2>();
        if !words.1.is_empty() {
            return None;
        }
        let words: Vec<_> = words
            .0
            .iter()
            .map(|word| {
                if little {
                    u16::from_le_bytes(*word)
                } else {
                    u16::from_be_bytes(*word)
                }
            })
            .collect();
        (
            String::from_utf16(&words).ok()?,
            if little {
                Encoding::Utf16Le
            } else {
                Encoding::Utf16Be
            },
        )
    } else {
        (std::str::from_utf8(bytes).ok()?.to_owned(), Encoding::Utf8)
    };
    if text.chars().any(|character| {
        character.is_control() && !matches!(character, '\n' | '\r' | '\t' | '\x0c')
    }) {
        return None;
    }
    Some((text, encoding))
}

pub fn encode_text(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let little = matches!(encoding, Encoding::Utf16Le);
            let mut bytes = if little {
                vec![255, 254]
            } else {
                vec![254, 255]
            };
            for unit in text.encode_utf16() {
                bytes.extend(if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            bytes
        }
    }
}

pub fn encode_new_file(path: &Path, text: &str) -> Result<Vec<u8>, String> {
    let suffix = path
        .extension()
        .and_then(|suffix| suffix.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match suffix.as_str() {
        "docx" => word_document(text),
        "pdf" | "doc" | "xls" | "xlsx" | "xlsm" | "ppt" | "pptx" | "pptm" | "docm"
        | "odt" | "ods" | "odp" | "zip" | "gz" | "exe" | "dll" | "png" | "jpg" | "jpeg"
        | "webp" | "gif" | "mp3" | "mp4" | "wav" | "gguf" | "safetensors" =>
            Err("Use a plain text extension such as .txt, .md, .csv, .json, or choose .docx for a Word document.".into()),
        _ => Ok(text.as_bytes().to_vec()),
    }
}

fn word_document(text: &str) -> Result<Vec<u8>, String> {
    const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    const RELATIONSHIPS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in [
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", RELATIONSHIPS),
    ] {
        zip.start_file(name, options).map_err(display)?;
        zip.write_all(content.as_bytes()).map_err(display)?;
    }
    zip.start_file("word/document.xml", options)
        .map_err(display)?;
    zip.write_all(br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#).map_err(display)?;
    for line in text.split('\n') {
        let clean = line.trim_end_matches('\r').replace(
            |character: char| character.is_control() && character != '\t',
            "",
        );
        let chunk = format!(
            r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            quick_xml::escape::escape(&clean)
        );
        zip.write_all(chunk.as_bytes()).map_err(display)?;
    }
    zip.write_all(b"</w:body></w:document>").map_err(display)?;
    Ok(zip.finish().map_err(display)?.into_inner())
}

pub fn extract(bytes: &[u8], size: u64) -> Extract {
    let data_complete = bytes.len() as u64 == size;
    if data_complete && bytes.starts_with(b"%PDF-") {
        return extracted("PDF OCR", crate::image_ocr::pdf_text(bytes));
    }
    if data_complete && bytes.starts_with(b"PK\x03\x04") {
        return extracted("Archive", archive_text(bytes));
    }
    if data_complete
        && (bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
    {
        return extracted("Image OCR", crate::image_ocr::recognize(bytes));
    }
    if let Some((mut text, _)) = decode_text(bytes) {
        if !data_complete {
            text.truncate(text.floor_char_boundary(MAX_EXTRACT_BYTES.min(text.len())));
            text.push_str("\n[File excerpt]");
        }
        return bounded("Text", text);
    }
    let hex = bytes
        .iter()
        .take(32)
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    bounded(
        "Binary metadata",
        format!(
            "File size: {size} bytes\nFirst bytes: {hex}\nNo text extractor is available for this file."
        ),
    )
}

fn extracted(kind: &'static str, result: Result<String, String>) -> Extract {
    bounded(
        kind,
        result.unwrap_or_else(|error| format!("Text extraction failed: {error}")),
    )
}

fn bounded(kind: &'static str, mut text: String) -> Extract {
    if text.len() > MAX_EXTRACT_BYTES {
        text.truncate(text.floor_char_boundary(MAX_EXTRACT_BYTES));
        text.push_str("\n[Excerpt shortened]");
    }
    Extract { kind, text }
}

fn archive_text(bytes: &[u8]) -> Result<String, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(display)?;
    let mut slides = Vec::new();
    let mut sheets = Vec::new();
    let mut listing = Vec::new();
    let mut docx = false;
    let mut opendocument = false;
    for name in archive.file_names() {
        if listing.len() < 100 {
            listing.push(name.to_owned());
        }
        if name == "word/document.xml" {
            docx = true;
        }
        if name == "content.xml" {
            opendocument = true;
        }
        if let Some(number) = indexed_part(name, "ppt/slides/slide") {
            slides.push((number, name.to_owned()));
        }
        if let Some(number) = indexed_part(name, "xl/worksheets/sheet") {
            sheets.push((number, name.to_owned()));
        }
    }
    if docx {
        return xml_text(&member(&mut archive, "word/document.xml")?, XmlKind::Word);
    }
    if opendocument {
        return xml_text(&member(&mut archive, "content.xml")?, XmlKind::OpenDocument);
    }
    if !slides.is_empty() {
        slides.sort_unstable();
        let mut output = String::new();
        for (index, name) in slides.iter().take(12) {
            output.push_str(&format!(
                "Slide {index}\n{}\n",
                xml_text(&member(&mut archive, name)?, XmlKind::Slides)?
            ));
            if output.len() >= MAX_EXTRACT_BYTES {
                break;
            }
        }
        if slides.len() > 12 {
            output.push_str("[Showing the first 12 slides.]");
        }
        return Ok(output);
    }
    if !sheets.is_empty() {
        sheets.sort_unstable();
        let shared = member(&mut archive, "xl/sharedStrings.xml").ok();
        let strings = shared
            .as_deref()
            .map(shared_strings)
            .transpose()?
            .unwrap_or_default();
        let mut output = String::new();
        for (index, name) in sheets.iter().take(8) {
            output.push_str(&format!(
                "Sheet {index}\n{}\n",
                worksheet(&member(&mut archive, name)?, &strings)?
            ));
            if output.len() >= MAX_EXTRACT_BYTES {
                break;
            }
        }
        if sheets.len() > 8 {
            output.push_str("[Showing the first 8 sheets.]");
        }
        return Ok(output);
    }
    listing.sort_unstable();
    Ok(format!(
        "ZIP archive — {} entries\n{}",
        archive.len(),
        listing.join("\n")
    ))
}

fn indexed_part(name: &str, prefix: &str) -> Option<u32> {
    name.strip_prefix(prefix)?
        .strip_suffix(".xml")?
        .parse()
        .ok()
}

fn member(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, String> {
    let file = archive.by_name(name).map_err(display)?;
    if file.size() > MAX_XML_BYTES {
        return Err(format!("{name} exceeds the 2 MiB document-part limit"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_XML_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(display)?;
    if bytes.len() as u64 > MAX_XML_BYTES {
        return Err("Document part expanded past its size limit".into());
    }
    Ok(bytes)
}

#[derive(Clone, Copy)]
enum XmlKind {
    Word,
    Slides,
    OpenDocument,
}

fn xml_text(bytes: &[u8], kind: XmlKind) -> Result<String, String> {
    let mut reader = Reader::from_reader(bytes);
    let mut out = String::new();
    let mut capturing = 0usize;
    loop {
        match reader.read_event().map_err(display)? {
            Event::Start(tag) if content_tag(tag.name().as_ref(), kind) => capturing += 1,
            Event::End(tag) if content_tag(tag.name().as_ref(), kind) => {
                capturing = capturing.saturating_sub(1);
                if matches!(kind, XmlKind::OpenDocument) {
                    out.push('\n');
                }
            }
            Event::End(tag) if matches!(tag.name().as_ref(), b"w:p" | b"a:p") => out.push('\n'),
            Event::Empty(tag) if matches!(tag.name().as_ref(), b"w:tab" | b"text:tab") => {
                out.push('\t')
            }
            Event::Empty(tag) if matches!(tag.name().as_ref(), b"w:br" | b"text:line-break") => {
                out.push('\n')
            }
            Event::Eof => break,
            event if capturing != 0 => append_xml(&mut out, event)?,
            _ => {}
        }
        if out.len() > MAX_EXTRACT_BYTES {
            break;
        }
    }
    Ok(out)
}

fn content_tag(name: &[u8], kind: XmlKind) -> bool {
    match kind {
        XmlKind::Word => name == b"w:t",
        XmlKind::Slides => name == b"a:t",
        XmlKind::OpenDocument => matches!(name, b"text:p" | b"text:h"),
    }
}

fn shared_strings(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut reader = Reader::from_reader(bytes);
    let mut values = Vec::new();
    let mut current = String::new();
    let mut capturing = false;
    loop {
        match reader.read_event().map_err(display)? {
            Event::Start(tag) if tag.local_name().as_ref() == b"t" => capturing = true,
            Event::End(tag) if tag.local_name().as_ref() == b"t" => capturing = false,
            Event::End(tag) if tag.local_name().as_ref() == b"si" => {
                values.push(std::mem::take(&mut current))
            }
            Event::Eof => return Ok(values),
            event if capturing => append_xml(&mut current, event)?,
            _ => {}
        }
    }
}

fn worksheet(bytes: &[u8], strings: &[String]) -> Result<String, String> {
    let mut reader = Reader::from_reader(bytes);
    let mut out = String::new();
    let mut current = String::new();
    let mut capturing = false;
    let mut shared = false;
    loop {
        match reader.read_event().map_err(display)? {
            Event::Start(tag) if tag.local_name().as_ref() == b"c" => {
                shared = tag
                    .try_get_attribute("t")
                    .map_err(display)?
                    .is_some_and(|attr| attr.value.as_ref() == b"s");
                if let Some(reference) = tag.try_get_attribute("r").map_err(display)? {
                    out.push_str(&String::from_utf8_lossy(&reference.value));
                    out.push('=');
                }
            }
            Event::Start(tag) if matches!(tag.local_name().as_ref(), b"t" | b"v") => {
                capturing = true
            }
            Event::End(tag) if matches!(tag.local_name().as_ref(), b"t" | b"v") => {
                capturing = false
            }
            Event::End(tag) if tag.local_name().as_ref() == b"c" => {
                let cell = if shared {
                    current
                        .parse::<usize>()
                        .ok()
                        .and_then(|id| strings.get(id))
                        .map_or(current.as_str(), String::as_str)
                } else {
                    &current
                };
                out.push_str(cell);
                out.push('\t');
                current.clear();
            }
            Event::End(tag) if tag.local_name().as_ref() == b"row" => out.push('\n'),
            Event::Eof => break,
            event if capturing => append_xml(&mut current, event)?,
            _ => {}
        }
        if out.len() > MAX_EXTRACT_BYTES {
            break;
        }
    }
    Ok(out)
}

fn append_xml(output: &mut String, event: Event<'_>) -> Result<(), String> {
    match event {
        Event::Text(value) => output.push_str(&value.decode().map_err(display)?),
        Event::CData(value) => output.push_str(&value.decode().map_err(display)?),
        Event::GeneralRef(reference) => {
            if let Some(character) = reference.resolve_char_ref().map_err(display)? {
                output.push(character);
            } else {
                match reference.as_ref() {
                    b"amp" => output.push('&'),
                    b"lt" => output.push('<'),
                    b"gt" => output.push('>'),
                    b"apos" => output.push('\''),
                    b"quot" => output.push('"'),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[tauri::command]
pub async fn read_document(request: Request<'_>) -> Result<Extract, String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected document bytes".into());
    };
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err("Choose a document under 24 MiB.".into());
    }
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || extract(&bytes, bytes.len() as u64))
        .await
        .map_err(display)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_a_word_document_and_recovers_escaped_text() {
        let bytes = encode_new_file(Path::new("example.docx"), "A < B & C\nSecond line").unwrap();
        let content = extract(&bytes, bytes.len() as u64);
        assert_eq!(content.text, "A < B & C\nSecond line\n");
        assert!(encode_new_file(Path::new("example.pdf"), "plain text").is_err());
    }

    #[test]
    fn worksheet_resolves_shared_strings_and_keeps_cell_addresses() {
        let shared = shared_strings(br#"<sst><si><t>Revenue &amp; costs</t></si></sst>"#).unwrap();
        let sheet = worksheet(br#"<worksheet><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="B1"><v>7</v></c></row></sheetData></worksheet>"#, &shared).unwrap();
        assert_eq!(sheet, "A1=Revenue & costs\tB1=7\t\n");
    }
}
