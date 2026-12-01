//! The `PlatformAdapter` marker trait: a supertrait over the four
//! fragment traits. Platform is chosen at compile time; an
//! unsupported platform is a compile error. Only the FFI `stub-adapter`
//! feature may use a stub that returns `not_supported` for everything.

pub mod action;
pub mod input;
pub mod observation;
pub mod system;

pub use action::ActionOps;
pub use input::InputOps;
pub use observation::ObservationOps;
pub use system::SystemOps;

/// Marker supertrait over the four fragments.
pub trait PlatformAdapter: ObservationOps + ActionOps + InputOps + SystemOps {}

/// Blanket implementation for anything implementing all four fragments.
impl<T> PlatformAdapter for T where T: ObservationOps + ActionOps + InputOps + SystemOps {}
