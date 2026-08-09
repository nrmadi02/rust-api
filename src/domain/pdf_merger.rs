type DynError = Box<dyn std::error::Error + Send + Sync>;

/// Merger untuk menggabungkan beberapa file PDF menjadi satu PDF.
pub trait PdfMerger: Send + Sync {
    /// Gabungkan PDF dalam urutan `inputs`. Setiap slice adalah raw PDF bytes.
    /// Mengembalikan satu PDF hasil gabungan dalam bentuk bytes.
    fn merge(&self, inputs: &[&[u8]]) -> Result<Vec<u8>, DynError>;
}
