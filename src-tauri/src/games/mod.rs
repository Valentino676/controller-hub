pub mod compatibility;
pub mod profile;
pub mod detection;
pub mod audio_features;
#[cfg(feature = "fivem-telemetry")]
pub mod audio_source_attribution;
pub mod process_audio;
pub mod process_audio_adapter;

// FiveM vehicle telemetry remains adapter-specific. HUD capture, consent and OCR
// are shared game-intelligence primitives and can be enabled independently for
// any supported game adapter through the game-hud-capture feature.
#[cfg(feature = "fivem-telemetry")]
pub mod telemetry_runtime;
#[cfg(feature = "game-hud-capture")]
pub mod hud_ocr;
#[cfg(all(feature = "game-hud-capture", target_os = "windows"))]
pub mod hud_capture;
#[cfg(feature = "game-hud-capture")]
pub mod hud_capture_consent;
#[cfg(feature = "fivem-telemetry")]
pub mod vehicle_reference;
#[cfg(feature = "fivem-telemetry")]
pub mod vehicle_meta_import;
#[cfg(feature = "fivem-telemetry")]
pub mod vehicle_attribution;
#[cfg(feature = "fivem-telemetry")]
pub mod vehicle_scene;
#[cfg(feature = "fivem-telemetry")]
pub mod telemetry_fusion;
#[cfg(feature = "fivem-telemetry")]
pub mod adaptive_haptics;
#[cfg(feature = "fivem-telemetry")]
pub mod telemetry;
#[cfg(feature = "fivem-telemetry")]
pub mod vehicle_learning;

pub mod event_core;

pub mod process_lifecycle_adapter;

#[cfg(feature = "fivem-adapter")]
pub mod fivem_adapter;

pub mod session_coordinator;
