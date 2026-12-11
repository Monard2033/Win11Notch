//! Local text extraction (OCR) for clipboard images via the built-in
//! `Windows.Media.Ocr` engine. Nothing leaves the machine; the engine uses the
//! user's Windows display languages.

use windows::core::Interface;
use windows::Foundation::IAsyncOperation;
use windows::Graphics::Imaging::BitmapDecoder;
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

use crate::services::ComGuard;

/// Recognize text in PNG-encoded image bytes. Blocking: call off the UI thread.
pub fn ocr_png(png: &[u8]) -> Result<String, String> {
    if png.is_empty() {
        return Err("No image data".into());
    }
    let _com = ComGuard::init_mta();
    let run = || -> windows::core::Result<String> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(png)?;
        let store: IAsyncOperation<u32> = writer.StoreAsync()?.cast()?;
        store.get()?;
        let _ = writer.DetachStream()?;
        stream.Seek(0)?;

        let decoder = BitmapDecoder::CreateAsync(&stream)?.get()?;
        let bitmap = decoder.GetSoftwareBitmapAsync()?.get()?;
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let result = engine.RecognizeAsync(&bitmap)?.get()?;
        // One output line per recognized line (Text() flattens everything to spaces).
        let mut out = String::new();
        for line in result.Lines()? {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&line.Text()?.to_string_lossy());
        }
        Ok(out)
    };
    match run() {
        Ok(text) if !text.trim().is_empty() => Ok(text.trim().to_string()),
        Ok(_) => Err("No text found in image".into()),
        Err(e) => Err(format!("OCR failed: {}", e.message())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs OCR_SAMPLE=<image path>"]
    fn live_sample() {
        let p = std::env::var("OCR_SAMPLE").expect("OCR_SAMPLE");
        let bytes = std::fs::read(p).unwrap();
        let text = ocr_png(&bytes).unwrap();
        eprintln!("OCR: {text}");
        assert!(!text.is_empty());
    }

    #[test]
    fn rejects_empty_input() {
        assert!(ocr_png(&[]).is_err());
    }
}
