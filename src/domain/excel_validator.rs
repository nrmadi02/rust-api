#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcelFormat {
    Xls,
    Xlsx,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcelInfo {
    pub file_size_bytes: u64,
    pub file_format: ExcelFormat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExcelValidationError {
    EmptyFile,
    FileTooLarge { max_mb: u64, actual_bytes: u64 },
    InvalidFormat,
}

pub trait ExcelValidator: Send + Sync {
    fn validate(&self, bytes: &[u8], extension: &str) -> Result<ExcelInfo, ExcelValidationError>;
}
