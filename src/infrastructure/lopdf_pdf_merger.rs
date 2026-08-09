use std::collections::BTreeMap;

use lopdf::{Document, Object, ObjectId};

use crate::domain::pdf_merger::PdfMerger;

type DynError = Box<dyn std::error::Error + Send + Sync>;

pub struct LopdfPdfMerger;

impl Default for LopdfPdfMerger {
    fn default() -> Self {
        Self
    }
}

impl LopdfPdfMerger {
    pub fn new() -> Self {
        Self
    }
}

impl PdfMerger for LopdfPdfMerger {
    fn merge(&self, inputs: &[&[u8]]) -> Result<Vec<u8>, DynError> {
        if inputs.is_empty() {
            return Err("No PDFs provided to merge".into());
        }

        // Load each document and renumber its objects to avoid ID collisions.
        let mut documents: Vec<Document> = Vec::with_capacity(inputs.len());
        let mut max_id = 1u32;
        for bytes in inputs {
            let mut doc = Document::load_mem(bytes)?;
            doc.renumber_objects_with(max_id);
            max_id = doc.max_id + 1;
            documents.push(doc);
        }

        // Collect every page object (in order) and every non-structural object.
        let mut documents_pages: BTreeMap<ObjectId, Object> = BTreeMap::new();
        let mut documents_objects: BTreeMap<ObjectId, Object> = BTreeMap::new();

        for doc in &documents {
            for (page_id, page_object) in doc.get_pages().into_values().map(|object_id| {
                (
                    object_id,
                    doc.get_object(object_id).expect("page object").to_owned(),
                )
            }) {
                documents_pages.insert(page_id, page_object);
            }
            documents_objects.extend(doc.objects.clone());
        }

        let mut merged = Document::with_version("1.5");

        let mut catalog_object: Option<(ObjectId, Object)> = None;
        let mut pages_object: Option<(ObjectId, Object)> = None;

        for (object_id, object) in documents_objects.into_iter() {
            match object.type_name().unwrap_or(b"") {
                b"Catalog" => {
                    catalog_object = Some((
                        if let Some((id, _)) = catalog_object {
                            id
                        } else {
                            object_id
                        },
                        object,
                    ));
                }
                b"Pages" => {
                    if let Ok(dictionary) = object.as_dict() {
                        let mut dictionary = dictionary.clone();
                        if let Some((_, Object::Dictionary(ref old_dictionary_object))) =
                            pages_object
                        {
                            dictionary.extend(old_dictionary_object);
                        }
                        pages_object = Some((
                            if let Some((id, _)) = pages_object {
                                id
                            } else {
                                object_id
                            },
                            Object::Dictionary(dictionary),
                        ));
                    }
                }
                b"Page" => {}
                b"Outlines" => {}
                b"Outline" => {}
                _ => {
                    merged.objects.insert(object_id, object);
                }
            }
        }

        let pages_object = pages_object.ok_or("Pages root not found")?;
        let catalog_object = catalog_object.ok_or("Catalog root not found")?;

        // Re-point every page at the merged Pages root.
        for (object_id, object) in documents_pages.iter() {
            if let Ok(dictionary) = object.as_dict() {
                let mut dictionary = dictionary.clone();
                dictionary.set("Parent", pages_object.0);
                merged
                    .objects
                    .insert(*object_id, Object::Dictionary(dictionary));
            }
        }

        let (page_id, page_object) = pages_object;
        if let Ok(dictionary) = page_object.as_dict() {
            let mut dictionary = dictionary.clone();
            dictionary.set("Count", documents_pages.len() as u32);
            dictionary.set(
                "Kids",
                documents_pages
                    .into_keys()
                    .map(Object::Reference)
                    .collect::<Vec<_>>(),
            );
            merged
                .objects
                .insert(page_id, Object::Dictionary(dictionary));
        }

        let (catalog_id, catalog_object) = catalog_object;
        if let Ok(dictionary) = catalog_object.as_dict() {
            let mut dictionary = dictionary.clone();
            dictionary.set("Pages", page_id);
            dictionary.remove(b"Outlines");
            merged
                .objects
                .insert(catalog_id, Object::Dictionary(dictionary));
        }

        merged.trailer.set("Root", catalog_id);
        merged.max_id = merged.objects.len() as u32;
        merged.renumber_objects();

        let mut buffer = Vec::new();
        merged.save_to(&mut buffer)?;
        Ok(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::pdf_validator::PdfValidator;
    use crate::infrastructure::pdf_validator::LopPdfValidator;
    use lopdf::{Stream, dictionary};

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
        let doc = Document::load_mem(bytes).expect("load merged pdf");
        doc.get_pages().len()
    }

    fn merge_pdf_bytes(inputs: &[&[u8]]) -> Vec<u8> {
        let merger = LopdfPdfMerger::new();
        merger.merge(inputs).expect("merge should succeed")
    }

    #[test]
    fn merges_two_pdfs_into_one() {
        let pdf_a = fixture_pdf(1);
        let pdf_b = fixture_pdf(2);

        let merged = merge_pdf_bytes(&[&pdf_a, &pdf_b]);
        assert_eq!(count_pages(&merged), 3);
        assert!(merged.starts_with(b"%PDF"));
    }

    #[test]
    fn empty_input_is_rejected() {
        let merger = LopdfPdfMerger::new();
        assert!(merger.merge(&[]).is_err());
    }

    #[test]
    fn merged_output_passes_validator() {
        let pdf_a = fixture_pdf(1);
        let merged = merge_pdf_bytes(&[&pdf_a]);
        let validator = LopPdfValidator::new(50);
        let info = validator.validate(&merged).expect("valid merged pdf");
        assert_eq!(info.page_count, 1);
        assert!(!info.is_encrypted);
    }
}
