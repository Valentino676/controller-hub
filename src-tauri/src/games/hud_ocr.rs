//! Windows-native OCR backend and conservative dashboard text parser.
//!
//! This module accepts only an in-memory BGRA frame. It never writes screenshots
//! to disk and deliberately extracts read-only dashboard values only.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudReading {
    pub confidence: f32,
    pub speed_kmh: Option<f32>,
    pub rpm: Option<f32>,
    pub gear: Option<i8>,
}

pub fn parse_hud_text(text: &str) -> Option<HudReading> {
    let tokens: Vec<String> = text
        .to_uppercase()
        .replace("U/MIN", "UMIN")
        .replace(',', ".")
        .split_whitespace()
        .map(|part| part.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-').to_owned())
        .filter(|part| !part.is_empty())
        .collect();

    let mut speed_kmh = None;
    let mut rpm = None;
    let mut gear = None;

    for (index, token) in tokens.iter().enumerate() {
        let previous = index.checked_sub(1).and_then(|i| tokens.get(i)).map(String::as_str);
        let next = tokens.get(index + 1).map(String::as_str);

        if matches!(token.as_str(), "KM/H" | "KMH" | "KPH" | "MPH") {
            if let Some(value) = previous.and_then(parse_number) {
                let kmh = if token == "MPH" { value * 1.609_344 } else { value };
                if (0.0..=600.0).contains(&kmh) && speed_kmh.is_none() {
                    speed_kmh = Some(kmh);
                }
            }
        }

        if token == "RPM" || token == "UMIN" {
            let value = next.and_then(parse_number).or_else(|| previous.and_then(parse_number));
            if let Some(value) = value.filter(|v| (0.0..=30_000.0).contains(v)) {
                rpm = Some(value);
            }
        }

        if matches!(token.as_str(), "GEAR" | "GANG") {
            if let Some(value) = next.and_then(parse_gear) {
                gear = Some(value);
            }
        }
    }

    if speed_kmh.is_none() && rpm.is_none() && gear.is_none() {
        return None;
    }

    Some(HudReading {
        // Windows.Media.Ocr does not expose a confidence score. Keep this below
        // the control-authority threshold; HUD text is context, never pedal input.
        confidence: 0.65,
        speed_kmh,
        rpm,
        gear,
    })
}

fn parse_number(value: &str) -> Option<f32> {
    let normalized = value.replace(',', ".");
    let parsed = normalized.parse::<f32>().ok()?;
    parsed.is_finite().then_some(parsed)
}

fn parse_gear(value: &str) -> Option<i8> {
    match value {
        "R" => Some(-1),
        "N" => Some(0),
        _ => value.parse::<i8>().ok().filter(|gear| (-1..=16).contains(gear)),
    }
}

#[cfg(target_os = "windows")]
pub fn recognize_bgra(width: u32, height: u32, pixels: &[u8]) -> Result<String, String> {
    use std::ptr::copy_nonoverlapping;
    use windows::{
        core::Interface,
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::Buffer,
        Win32::System::WinRT::{
            IBufferByteAccess, RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
        },
    };

    // OCR is executed on its dedicated worker, never on the HID or UI thread.
    // Initialize the Windows Runtime apartment for this call and always balance
    // successful initialization, including every early-return path.
    struct RoApartment;
    impl Drop for RoApartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize(); }
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
        .map_err(|error| format!("Windows OCR Runtime-Initialisierung fehlgeschlagen: {error}"))?;
    let _apartment = RoApartment;
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err("HUD-Bildgröße ist ungültig.".into());
    }
    let byte_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or("HUD-Bildgröße überschreitet den erlaubten Bereich.")?;
    if byte_len != pixels.len() || byte_len > 8 * 1024 * 1024 {
        return Err("HUD-Bilddaten sind unvollständig oder größer als 8 MiB.".into());
    }
    let max_dimension = OcrEngine::MaxImageDimension()
        .map_err(|error| format!("Windows OCR-Grenzwerte konnten nicht gelesen werden: {error}"))?;
    if width > max_dimension || height > max_dimension {
        return Err(format!("HUD-Bild überschreitet die OCR-Grenze von {max_dimension} Pixeln."));
    }

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|error| format!("Windows-OCR ist nicht verfügbar (Sprachpaket prüfen): {error}"))?;
    let buffer = Buffer::Create(byte_len as u32)
        .map_err(|error| format!("OCR-Bildpuffer konnte nicht erstellt werden: {error}"))?;
    buffer.SetLength(byte_len as u32)
        .map_err(|error| format!("OCR-Bildpuffer konnte nicht dimensioniert werden: {error}"))?;
    let access: IBufferByteAccess = buffer.cast()
        .map_err(|error| format!("OCR-Bildpuffer ist nicht zugreifbar: {error}"))?;
    let destination = unsafe { access.Buffer() }
        .map_err(|error| format!("OCR-Bildpuffer konnte nicht geöffnet werden: {error}"))?;
    if destination.is_null() {
        return Err("Windows hat einen leeren OCR-Bildpuffer geliefert.".into());
    }
    unsafe { copy_nonoverlapping(pixels.as_ptr(), destination, byte_len); }

    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
    ).map_err(|error| format!("OCR-Bitmap konnte nicht erstellt werden: {error}"))?;
    let result = engine.RecognizeAsync(&bitmap)
        .map_err(|error| format!("Windows-OCR konnte nicht gestartet werden: {error}"))?
        .join()
        .map_err(|error| format!("Windows-OCR ist fehlgeschlagen: {error}"))?;
    result.Text()
        .map(|text| text.to_string())
        .map_err(|error| format!("OCR-Text konnte nicht gelesen werden: {error}"))
}

#[cfg(not(target_os = "windows"))]
pub fn recognize_bgra(_width: u32, _height: u32, _pixels: &[u8]) -> Result<String, String> {
    Err("Lokale HUD-OCR wird nur unter Windows unterstützt.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metric_speed_rpm_and_gear() {
        let reading = parse_hud_text("128 KM/H 4200 RPM GEAR 5").unwrap();
        assert_eq!(reading.speed_kmh, Some(128.0));
        assert_eq!(reading.rpm, Some(4200.0));
        assert_eq!(reading.gear, Some(5));
        assert!(reading.confidence < 0.80);
    }

    #[test]
    fn parses_rpm_with_slash_unit_after_normalization() {
        let reading = parse_hud_text("U/MIN 3600").unwrap();
        assert_eq!(reading.rpm, Some(3600.0));
    }

    #[test]
    fn converts_explicit_mph_to_kmh() {
        let reading = parse_hud_text("60 MPH").unwrap();
        assert!((reading.speed_kmh.unwrap() - 96.56064).abs() < 0.01);
    }

    #[test]
    fn accepts_reverse_and_neutral_gears() {
        assert_eq!(parse_hud_text("GEAR R").unwrap().gear, Some(-1));
        assert_eq!(parse_hud_text("GANG N").unwrap().gear, Some(0));
    }

    #[test]
    fn ignores_unlabelled_numbers_and_out_of_range_values() {
        assert!(parse_hud_text("128 4200 5").is_none());
        assert!(parse_hud_text("999 KM/H").is_none());
        assert!(parse_hud_text("GEAR 99").is_none());
    }

    #[test]
    fn rejects_empty_or_unrelated_text() {
        assert!(parse_hud_text("").is_none());
        assert!(parse_hud_text("FiveM Grand Theft Auto").is_none());
    }
}
