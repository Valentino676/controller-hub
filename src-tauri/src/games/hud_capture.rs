//! Consent-gated, in-memory capture of the verified FiveM game window.
//!
//! Uses Windows Graphics Capture (WGC), not GDI or injected hooks. WGC retains
//! the operating-system capture border/indicator. Frames are never written to
//! disk and are bounded/downscaled before they leave the capture callback.
#![cfg(target_os = "windows")]

use std::error::Error;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::Duration;
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_SOURCE_FRAME_BYTES: usize = 64 * 1024 * 1024;
const MAX_WIDTH: u32 = 1_920;
const MAX_HEIGHT: u32 = 1_080;
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug)]
pub struct CapturedHudFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

type CaptureError = Box<dyn Error + Send + Sync>;

#[derive(Clone)]
struct CaptureFlags {
    sender: SyncSender<Result<CapturedHudFrame, String>>,
    consent: super::hud_capture_consent::RuntimeConsent,
    consent_generation: u64,
}

struct FirstFrameHandler {
    flags: CaptureFlags,
}

impl GraphicsCaptureApiHandler for FirstFrameHandler {
    type Flags = CaptureFlags;
    type Error = CaptureError;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { flags: ctx.flags })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame<'_>,
        capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        if !self.flags.consent.is_granted_for_generation(self.flags.consent_generation) {
            let _ = self.flags.sender.try_send(Err("HUD-Aufnahme wurde vor dem ersten Bild widerrufen.".into()));
            capture_control.stop();
            return Ok(());
        }
        let width = frame.width();
        let height = frame.height();
        let source_len = source_frame_byte_len(width, height)
            .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidData, message))?;
        let frame_buffer = frame.buffer()?;
        let mut packed = Vec::new();
        let pixels = frame_buffer.as_nopadding_buffer(&mut packed);
        if pixels.len() != source_len {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "HUD-Aufnahme enthält unvollständige BGRA-Pixeldaten.").into());
        }
        let normalized = normalize_bgra(width, height, pixels)
            .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidData, message))?;
        let _ = self.flags.sender.try_send(Ok(normalized));
        capture_control.stop();
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        let _ = self.flags.sender.try_send(Err("Das FiveM-Fenster wurde während der Aufnahme geschlossen.".into()));
        Ok(())
    }
}

/// Captures one frame from a visible, capturable top-level window owned by the
/// already-verified FiveM game PID. This function does not perform process
/// discovery itself: callers must pass the live game-process identity, not a
/// launcher PID. A fresh WGC session is used per request; the caller must rate
/// limit requests to at most 5 per second.
pub fn capture_one_frame_for_process(
    process_id: u32,
    consent: super::hud_capture_consent::RuntimeConsent,
    consent_generation: u64,
) -> Result<CapturedHudFrame, String> {
    if process_id == 0 {
        return Err("Ungültige FiveM-Prozess-ID für HUD-Aufnahme.".into());
    }

    let mut matching_windows = Window::enumerate()
        .map_err(|error| format!("FiveM-Fenster konnten nicht ermittelt werden: {error}"))?
        .into_iter()
        .filter(|window| window.is_valid() && window.process_id().ok() == Some(process_id));
    let window = matching_windows
        .next()
        .ok_or("Kein sichtbares, aufnahmefähiges Fenster des verifizierten FiveM-Prozesses gefunden.")?;
    if matching_windows.next().is_some() {
        return Err("Mehrere Fenster gehören zum FiveM-GTA-Prozess. HUD-Aufnahme wird aus Sicherheitsgründen nicht gestartet.".into());
    }

    let (sender, receiver) = sync_channel(1);
    let settings = Settings::new(
        window,
        CursorCaptureSettings::Default,
        // Keep the system's normal capture border/indicator behavior enabled.
        DrawBorderSettings::WithBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        CaptureFlags { sender, consent, consent_generation },
    );

    let control = FirstFrameHandler::start_free_threaded(settings)
        .map_err(|error| format!("Windows Graphics Capture konnte nicht gestartet werden: {error}"))?;

    let received = match receiver.recv_timeout(CAPTURE_TIMEOUT) {
        Ok(frame) => frame,
        Err(error) => {
            // Do not detach a native capture worker when no frame arrives.
            // stop() consumes the capture control and performs the native
            // worker shutdown; it must not be followed by a second wait call.
            let _ = control.stop();
            return Err(format!("Kein HUD-Bild innerhalb des Zeitlimits empfangen: {error}"));
        }
    };
    // The callback stops after its first frame. Joining here ensures the
    // capture session and its native resources are released before returning.
    control.wait()
        .map_err(|error| format!("HUD-Aufnahme konnte nicht sauber beendet werden: {error}"))?;

    received
}

/// Packs BGRA pixels to a bounded 1080p maximum. This keeps OCR input below
/// its 8 MiB limit even when the game runs at 1440p/4K.
fn source_frame_byte_len(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err("HUD-Aufnahme besitzt eine leere Bildgröße.".into());
    }
    let expected = (width as usize).checked_mul(height as usize)
        .and_then(|count| count.checked_mul(4))
        .ok_or("HUD-Aufnahmegröße ist ungültig.")?;
    if expected > MAX_SOURCE_FRAME_BYTES {
        return Err("HUD-Quellbild überschreitet das 64-MiB-Aufnahmebudget.".into());
    }
    Ok(expected)
}

fn normalize_bgra(width: u32, height: u32, pixels: &[u8]) -> Result<CapturedHudFrame, String> {
    let expected = source_frame_byte_len(width, height)?;
    if expected != pixels.len() {
        return Err("HUD-Aufnahme enthält unvollständige BGRA-Pixeldaten.".into());
    }

    let scale = (MAX_WIDTH as f64 / width as f64)
        .min(MAX_HEIGHT as f64 / height as f64)
        .min(1.0);
    let out_width = ((width as f64 * scale).floor() as u32).max(1);
    let out_height = ((height as f64 * scale).floor() as u32).max(1);
    let output_len = (out_width as usize).checked_mul(out_height as usize)
        .and_then(|count| count.checked_mul(4))
        .ok_or("Skalierte HUD-Aufnahmegröße ist ungültig.")?;
    if output_len > MAX_FRAME_BYTES {
        return Err("Skalierte HUD-Aufnahme überschreitet das 8-MiB-Limit.".into());
    }

    let mut output = vec![0u8; output_len];
    for y in 0..out_height {
        let source_y = ((y as u64 * height as u64) / out_height as u64) as usize;
        for x in 0..out_width {
            let source_x = ((x as u64 * width as u64) / out_width as u64) as usize;
            let source = (source_y * width as usize + source_x) * 4;
            let target = (y as usize * out_width as usize + x as usize) * 4;
            output[target..target + 4].copy_from_slice(&pixels[source..source + 4]);
        }
    }

    Ok(CapturedHudFrame { width: out_width, height: out_height, bgra: output })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_small_frames_without_resampling() {
        let pixels = vec![7u8; 4 * 2 * 4];
        let frame = normalize_bgra(4, 2, &pixels).unwrap();
        assert_eq!((frame.width, frame.height), (4, 2));
        assert_eq!(frame.bgra, pixels);
    }

    #[test]
    fn downsamples_large_frames_to_the_ocr_budget() {
        let width = 3_840;
        let height = 2_160;
        let pixels = vec![0u8; width as usize * height as usize * 4];
        let frame = normalize_bgra(width, height, &pixels).unwrap();
        assert_eq!((frame.width, frame.height), (1_920, 1_080));
        assert!(frame.bgra.len() <= MAX_FRAME_BYTES);
    }

    #[test]
    fn rejects_incomplete_pixel_buffers() {
        assert!(normalize_bgra(2, 2, &[0; 15]).is_err());
    }

    #[test]
    fn rejects_empty_dimensions() {
        assert!(normalize_bgra(0, 2, &[]).is_err());
    }

    #[test]
    fn rejects_source_frames_over_the_temporary_memory_budget_before_copying() {
        assert!(source_frame_byte_len(8_192, 4_320).is_err());
    }
}
