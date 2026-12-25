pub mod german;
pub mod sinhala;
pub mod spanish;

use crate::{Action, KeyEvent};

/// Common interface implemented by every stateful layout processor.
pub trait LayoutProcessor {
    fn process_key(&mut self, event: KeyEvent) -> Action;
    fn flush(&mut self) -> Option<String>;
    fn reset(&mut self);
    fn preedit(&self) -> String;
}
