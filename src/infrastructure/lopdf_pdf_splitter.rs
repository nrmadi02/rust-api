use lopdf::Document;

use crate::domain::pdf_splitter::{PageRange, PdfSplitter, SplitPdfPart};

type DynError = Box<dyn std::error::Error + Send + Sync>;

pub struct LopdfPdfSplitter;

impl Default for LopdfPdfSplitter {
    fn default() -> Self {
        Self
    }
}

impl LopdfPdfSplitter {
    pub fn new() -> Self {
        Self
    }

    /// Build a new PDF containing only the pages in `range`.
    /// Strategy: load the full document, delete every page NOT in the range,
    /// then prune unused objects and renumber. Returns the serialized bytes.
    fn extract_range(&self, input: &[u8], range: &PageRange) -> Result<Vec<u8>, DynError> {
        let mut doc = Document::load_mem(input)?;

        let total_pages = doc.get_pages().len() as u32;
        if range.start > total_pages || range.end > total_pages || range.start > range.end {
            return Err(format!(
                "invalid range '{}' for a {}-page document",
                range.to_spec_string(),
                total_pages
            )
            .into());
        }

        let pages_to_delete: Vec<u32> = (1..=total_pages)
            .filter(|p| *p < range.start || *p > range.end)
            .collect();

        if !pages_to_delete.is_empty() {
            doc.delete_pages(&pages_to_delete);
        }
        doc.prune_objects();
        doc.renumber_objects();

        let mut buffer = Vec::new();
        doc.save_to(&mut buffer)?;
        Ok(buffer)
    }
}

impl PdfSplitter for LopdfPdfSplitter {
    fn split(&self, input: &[u8], ranges: &[PageRange]) -> Result<Vec<SplitPdfPart>, DynError> {
        if ranges.is_empty() {
            return Err("no ranges provided to split".into());
        }

        let mut parts = Vec::with_capacity(ranges.len());
        for range in ranges {
            let bytes = self.extract_range(input, range)?;
            parts.push(SplitPdfPart {
                range: *range,
                bytes,
            });
        }
        Ok(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::pdf_splitter::{parse_page_ranges, validate_ranges_against_page_count};
    use crate::domain::pdf_validator::PdfValidator;
    use crate::infrastructure::pdf_validator::LopPdfValidator;
    use lopdf::{Object, Stream, dictionary};

    fn fixture_pdf(page_count: usize) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut page_ids = Vec::new();
        for _ in 0..page_count {
            let content_id = doc.add_object(Stream::new(dictionary! {}, b"".to_vec()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Contents" => content_id,
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            });
            page_ids.push(Object::Reference(page_id));
        }
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => page_ids,
            "Count" => page_count as i64,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut buffer = Vec::new();
        doc.save_to(&mut buffer).expect("serialize pdf");
        buffer
    }

    fn count_pages(bytes: &[u8]) -> usize {
        Document::load_mem(bytes)
            .expect("load pdf")
            .get_pages()
            .len()
    }

    #[test]
    fn splits_5_page_pdf_into_two_parts() {
        let splitter = LopdfPdfSplitter::new();
        let pdf = fixture_pdf(5);
        let ranges = parse_page_ranges("1-2,4-5").expect("parse");

        let parts = splitter.split(&pdf, &ranges).expect("split");
        assert_eq!(parts.len(), 2);
        assert_eq!(count_pages(&parts[0].bytes), 2);
        assert_eq!(count_pages(&parts[1].bytes), 2);
        assert!(parts[0].bytes.starts_with(b"%PDF"));
        assert!(parts[1].bytes.starts_with(b"%PDF"));
    }

    #[test]
    fn identity_range_returns_full_document() {
        let splitter = LopdfPdfSplitter::new();
        let pdf = fixture_pdf(5);
        let ranges = parse_page_ranges("1-5").expect("parse");

        let parts = splitter.split(&pdf, &ranges).expect("split");
        assert_eq!(parts.len(), 1);
        assert_eq!(count_pages(&parts[0].bytes), 5);
    }

    #[test]
    fn each_part_passes_validator() {
        let splitter = LopdfPdfSplitter::new();
        let pdf = fixture_pdf(5);
        let ranges = parse_page_ranges("1-2,4-5").expect("parse");
        let validator = LopPdfValidator::new(50);

        let parts = splitter.split(&pdf, &ranges).expect("split");
        for part in &parts {
            let info = validator.validate(&part.bytes).expect("valid part pdf");
            assert!(!info.is_encrypted);
        }
    }

    #[test]
    fn empty_ranges_are_rejected() {
        let splitter = LopdfPdfSplitter::new();
        let pdf = fixture_pdf(3);
        assert!(splitter.split(&pdf, &[]).is_err());
    }

    #[test]
    fn out_of_bounds_range_errors() {
        let splitter = LopdfPdfSplitter::new();
        let pdf = fixture_pdf(3);
        let ranges = parse_page_ranges("2-4").expect("parse");

        // Ranges are expected to be pre-validated by the use case, but the
        // splitter should still guard against out-of-bounds input.
        assert!(splitter.split(&pdf, &ranges).is_err());
    }

    #[test]
    fn validated_ranges_accepted() {
        let ranges = parse_page_ranges("1-2,4-5").expect("parse");
        assert!(validate_ranges_against_page_count(&ranges, 5).is_ok());
        assert!(validate_ranges_against_page_count(&ranges, 4).is_err());
    }
}
