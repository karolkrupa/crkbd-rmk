#![no_main]
#![no_std]

mod deep_sleep;

use rmk::macros::rmk_peripheral;

#[rmk_peripheral(id = 0)]
mod keyboard_peripheral {
    /// Deep sleep po bezczynności i po utracie lewej połówki.
    #[register_processor(event)]
    fn sleeper() {
        crate::deep_sleep::DeepSleep::peripheral()
    }
}
