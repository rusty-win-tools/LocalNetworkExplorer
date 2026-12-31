#[path = r"..\..\..\src\browser.rs"]
pub mod browser;
#[path = r"..\..\..\src\location.rs"]
pub mod location;
#[path = r"..\..\..\src\worker.rs"]
pub mod worker;

// Favorites uses the shell's atomic file writer, not any classic UI controls.
extern crate self as pulse_ui;
pub mod store;
pub use store::save;
