/// Internal Flash utilization ratio for a flashed or built firmware image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirmwareUsage {
    pub flash_bytes: usize,
    pub flash_capacity: usize,
}

impl FirmwareUsage {
    #[must_use]
    pub fn utilization(&self) -> f64 {
        if self.flash_capacity == 0 {
            return 0.0;
        }
        (self.flash_bytes as f64 / self.flash_capacity as f64).min(1.0)
    }
}

/// An allocated ELF section and its runtime address and size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwareSection {
    pub index: usize,
    pub name: String,
    pub address: u64,
    pub bytes: usize,
}
