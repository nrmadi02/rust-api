#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PptFormat {
    Ppt,
    Pptx,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PptInfo {
    pub file_size_bytes: u64,
    pub file_format: PptFormat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PptValidationError {
    EmptyFile,
    FileTooLarge { max_mb: u64, actual_bytes: u64 },
    InvalidFormat,
}

pub trait PptValidator: Send + Sync {
    fn validate(&self, bytes: &[u8], extension: &str) -> Result<PptInfo, PptValidationError>;
}
