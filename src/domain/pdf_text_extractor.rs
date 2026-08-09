type DynError = Box<dyn std::error::Error + Send + Sync>;

/// Hasil ekstraksi teks dari sebuah file PDF.
#[derive(Debug, Clone)]
pub struct ExtractedPdfText {
    pub text: String,
    pub page_count: usize,
}

/// Ekstraktor teks mentah dari bytes PDF.
pub trait PdfTextExtractor: Send + Sync {
    /// Ekstrak semua teks yang dapat diekstrak dari bytes PDF.
    fn extract(&self, input: &[u8]) -> Result<ExtractedPdfText, DynError>;
}
