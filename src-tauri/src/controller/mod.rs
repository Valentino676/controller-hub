pub mod model;
pub mod output;
mod output_worker;
pub mod service;
#[cfg(feature = "fivem-xinput")]
pub mod virtual_output;

pub use model::{ControllerInput, ControllerSnapshot, ControllerState, DetectedController, HidLatencyMetrics};
pub use service::ControllerService;
