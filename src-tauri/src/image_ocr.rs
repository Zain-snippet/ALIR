use tauri::ipc::{InvokeBody, Request};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::{BitmapDecoder, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 2048;

#[tauri::command]
pub async fn read_image_text(request: Request<'_>) -> Result<String, String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected image bytes".into());
    };
    if bytes.len() > MAX_IMAGE_BYTES || bytes.is_empty() {
        return Err("Image exceeds the local OCR limit".into());
    }
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || recognize(&bytes))
        .await
        .map_err(|error| error.to_string())?
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: the guard is dropped by the same thread that initialized WinRT.
        unsafe { RoUninitialize() }
    }
}

pub fn recognize(bytes: &[u8]) -> Result<String, String> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") && !bytes.starts_with(b"\xff\xd8\xff") {
        return Err("Image OCR accepts PNG and JPEG data.".into());
    }
    // SAFETY: initialize a multithreaded WinRT apartment on the blocking task thread.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(display)?;
    let _apartment = Apartment;
    recognize_stream(&input_stream(bytes)?)
}

fn input_stream(bytes: &[u8]) -> Result<InMemoryRandomAccessStream, String> {
    let stream = InMemoryRandomAccessStream::new().map_err(display)?;
    let writer = DataWriter::new().map_err(display)?;
    writer.WriteBytes(bytes).map_err(display)?;
    let buffer = writer.DetachBuffer().map_err(display)?;
    let copied = stream
        .WriteAsync(&buffer)
        .and_then(|operation| operation.join())
        .map_err(display)?;
    if copied as usize != bytes.len() {
        return Err("Windows did not read the full image".into());
    }
    stream.Seek(0).map_err(display)?;
    Ok(stream)
}

fn recognize_stream(stream: &InMemoryRandomAccessStream) -> Result<String, String> {
    let decoder = BitmapDecoder::CreateAsync(stream)
        .and_then(|operation| operation.join())
        .map_err(display)?;
    let limit = MAX_IMAGE_SIDE.min(OcrEngine::MaxImageDimension().map_err(display)?);
    if decoder
        .PixelWidth()
        .map_err(display)?
        .max(decoder.PixelHeight().map_err(display)?)
        > limit
    {
        return Err(format!("Image OCR is limited to {limit} pixels per side."));
    }
    let bitmap = decoder
        .GetSoftwareBitmapAsync()
        .and_then(|operation| operation.join())
        .map_err(display)?;
    let bitmap = SoftwareBitmap::Convert(&bitmap, BitmapPixelFormat::Gray8).map_err(display)?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "No Windows OCR language is available for your profile.".to_string())?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .and_then(|operation| operation.join())
        .map_err(display)?;
    let lines = result.Lines().map_err(display)?;
    let mut text = String::new();
    for index in 0..lines.Size().map_err(display)? {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(
            &lines
                .GetAt(index)
                .and_then(|line| line.Text())
                .map_err(display)?
                .to_string_lossy(),
        );
    }
    if text.trim().is_empty() {
        return Err("Windows OCR found no readable text in this image.".into());
    }
    Ok(text)
}

pub fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(display)?;
    let _apartment = Apartment;
    let input = input_stream(bytes)?;
    let pdf = PdfDocument::LoadFromStreamAsync(&input)
        .and_then(|operation| operation.join())
        .map_err(display)?;
    let pages = pdf.PageCount().map_err(display)?;
    let mut text = String::new();
    for index in 0..pages.min(4) {
        let page = pdf.GetPage(index).map_err(display)?;
        let size = page.Size().map_err(display)?;
        let max = size.Width.max(size.Height);
        if !max.is_finite() || max <= 0.0 {
            return Err("Invalid PDF page size".into());
        }
        let scale = (MAX_IMAGE_SIDE - 2) as f32 / max;
        let options = PdfPageRenderOptions::new().map_err(display)?;
        options
            .SetDestinationWidth((size.Width * scale).round().max(1.0) as u32)
            .map_err(display)?;
        options
            .SetDestinationHeight((size.Height * scale).round().max(1.0) as u32)
            .map_err(display)?;
        let output = InMemoryRandomAccessStream::new().map_err(display)?;
        page.RenderWithOptionsToStreamAsync(&output, &options)
            .and_then(|operation| operation.join())
            .map_err(display)?;
        output.Seek(0).map_err(display)?;
        let recognized = recognize_stream(&output).unwrap_or_else(|error| format!("[{error}]"));
        text.push_str(&format!("Page {}\n{recognized}\n\n", index + 1));
        page.Close().map_err(display)?;
    }
    if pages > 4 {
        text.push_str(&format!("[Showing the first 4 of {pages} pages.]"));
    }
    Ok(text)
}

fn display(error: windows::core::Error) -> String {
    format!("Windows OCR: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_data_that_is_not_a_supported_image() {
        assert!(
            recognize(b"plain text")
                .unwrap_err()
                .contains("PNG and JPEG")
        );
    }

    #[test]
    #[ignore = "requires the local Windows PDF renderer and English OCR language"]
    fn reads_text_from_a_rendered_pdf_page() {
        let content = "BT /F1 54 Tf 42 200 Td (ALIR TEST) Tj ET";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_owned(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        ));
        let text = pdf_text(pdf.as_bytes()).unwrap();
        assert!(text.contains("ALIR TEST"), "{text}");
    }

    #[test]
    #[ignore = "requires Windows OCR languages and ALIR_TEST_OCR_IMAGE with visible ALIR TEST text"]
    fn reads_text_from_a_real_image() {
        let path = std::env::var_os("ALIR_TEST_OCR_IMAGE").unwrap();
        let recognized = recognize(&std::fs::read(path).unwrap()).unwrap();
        assert!(
            recognized.to_uppercase().contains("ALIR TEST"),
            "{recognized:?}"
        );
    }
}
