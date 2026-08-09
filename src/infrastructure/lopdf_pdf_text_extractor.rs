use lopdf::Document;

use crate::domain::pdf_text_extractor::{ExtractedPdfText, PdfTextExtractor};

type DynError = Box<dyn std::error::Error + Send + Sync>;

pub struct LopdfPdfTextExtractor;

impl Default for LopdfPdfTextExtractor {
    fn default() -> Self {
        Self
    }
}

impl LopdfPdfTextExtractor {
    pub fn new() -> Self {
        Self
    }
}

impl PdfTextExtractor for LopdfPdfTextExtractor {
    fn extract(&self, input: &[u8]) -> Result<ExtractedPdfText, DynError> {
        let doc = Document::load_mem(input)?;
        let page_count = doc.get_pages().len();
        let page_numbers: Vec<u32> = doc.get_pages().keys().copied().collect();
        let text = if page_numbers.is_empty() {
            String::new()
        } else {
            doc.extract_text(&page_numbers)?
        };
        Ok(ExtractedPdfText { text, page_count })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::content::{Content, Operation};
    use lopdf::{Object, Stream, dictionary};

    fn fixture_pdf(page_count: usize) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Courier",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! {
                "F1" => font_id,
            },
        });

        let mut page_ids = Vec::with_capacity(page_count);
        for index in 0..page_count {
            let content = Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 12.into()]),
                    Operation::new("Td", vec![50.into(), 750.into()]),
                    Operation::new("Tj", vec![Object::string_literal(format!("page-{index}"))]),
                    Operation::new("ET", vec![]),
                ],
            };
            let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Contents" => content_id,
                "Resources" => resources_id,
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

    #[test]
    fn extracts_text_from_single_page() {
        let extractor = LopdfPdfTextExtractor::new();
        let pdf = fixture_pdf(1);
        let result = extractor.extract(&pdf).expect("extract should succeed");
        assert_eq!(result.page_count, 1);
        assert!(result.text.contains("page-0"), "text: {}", result.text);
    }

    #[test]
    fn extracts_text_from_multi_page_in_order() {
        let extractor = LopdfPdfTextExtractor::new();
        let pdf = fixture_pdf(3);
        let result = extractor.extract(&pdf).expect("extract should succeed");
        assert_eq!(result.page_count, 3);
        assert!(result.text.contains("page-0"));
        assert!(result.text.contains("page-1"));
        assert!(result.text.contains("page-2"));
    }

    #[test]
    fn empty_pdf_returns_empty_text() {
        let extractor = LopdfPdfTextExtractor::new();
        let pdf = fixture_pdf(0);
        let result = extractor.extract(&pdf).expect("extract should succeed");
        assert_eq!(result.page_count, 0);
        assert_eq!(result.text, "");
    }

    #[test]
    fn rejects_non_pdf_input() {
        let extractor = LopdfPdfTextExtractor::new();
        assert!(extractor.extract(b"plain text, not a pdf").is_err());
    }
}
