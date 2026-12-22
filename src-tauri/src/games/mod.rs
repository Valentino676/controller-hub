pub mod compatibility;
pub mod profile;
pub mod detection;
pub mod audio_features;
pub mod process_audio;
pub mod telemetry;
pub mod vehicle_learning;

#[cfg(target_os = "windows")]
pub mod telemetry_runtime;
