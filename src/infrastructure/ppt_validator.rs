use crate::domain::ppt_validator::{PptFormat, PptInfo, PptValidationError, PptValidator};

pub struct SimplePptValidator {
    max_upload_size_mb: u64,
}

impl SimplePptValidator {
    pub fn new(max_upload_size_mb: u64) -> Self {
        Self { max_upload_size_mb }
    }
}

impl PptValidator for SimplePptValidator {
    fn validate(&self, bytes: &[u8], extension: &str) -> Result<PptInfo, PptValidationError> {
        if bytes.is_empty() {
            return Err(PptValidationError::EmptyFile);
        }

        let file_size_bytes = bytes.len() as u64;
        let max_bytes = self.max_upload_size_mb * 1024 * 1024;

        if file_size_bytes > max_bytes {
            return Err(PptValidationError::FileTooLarge {
                max_mb: self.max_upload_size_mb,
                actual_bytes: file_size_bytes,
            });
        }

        let ext_lower = extension.to_lowercase();
        let format = match ext_lower.as_str() {
            "pptx" => {
                if !is_zip_magic(bytes) {
                    return Err(PptValidationError::InvalidFormat);
                }
                if !ooxml_has_entry(bytes, "ppt/presentation.xml") {
                    return Err(PptValidationError::InvalidFormat);
                }
                PptFormat::Pptx
            }
            "ppt" => {
                if !is_ole_magic(bytes) {
                    return Err(PptValidationError::InvalidFormat);
                }
                PptFormat::Ppt
            }
            _ => return Err(PptValidationError::InvalidFormat),
        };

        Ok(PptInfo {
            file_size_bytes,
            file_format: format,
        })
    }
}

fn is_zip_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0..4] == [0x50, 0x4B, 0x03, 0x04]
}

fn is_ole_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && bytes[0..8] == [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]
}

/// Verify the ZIP container is a genuine OOXML package by checking for a type-defining
/// entry (see `word_validator.rs` for rationale).
fn ooxml_has_entry(bytes: &[u8], entry_name: &str) -> bool {
    let cursor = std::io::Cursor::new(bytes);
    let Ok(mut archive) = zip::ZipArchive::new(cursor) else {
        return false;
    };
    for i in 0..archive.len() {
        if let Ok(file) = archive.by_index(i) {
            if file.name() == entry_name {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal in-memory ZIP containing the named entries.
    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buf);
            let opts =
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
            for (name, data) in entries {
                writer.start_file(name, opts).expect("start_file");
                std::io::Write::write_all(&mut writer, data).expect("write");
            }
            writer.finish().expect("finish");
        }
        buf.into_inner()
    }

    #[test]
    fn accepts_valid_pptx() {
        let validator = SimplePptValidator::new(10);
        let pptx = build_zip(&[("ppt/presentation.xml", b"<pres/>"), ("[Content_Types].xml", b"<ct/>")]);
        let result = validator.validate(&pptx, "pptx");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().file_format, PptFormat::Pptx);
    }

    #[test]
    fn rejects_zip_without_pptx_entry() {
        // Genuine ZIP but not a pptx (missing ppt/presentation.xml). Catches cross-format bypass.
        let validator = SimplePptValidator::new(10);
        let fake = build_zip(&[("word/document.xml", b"<doc/>")]);
        let result = validator.validate(&fake, "pptx");
        assert_eq!(result, Err(PptValidationError::InvalidFormat));
    }

    #[test]
    fn accepts_valid_ppt_magic() {
        let validator = SimplePptValidator::new(10);
        let bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        let result = validator.validate(&bytes, "ppt");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().file_format, PptFormat::Ppt);
    }

    #[test]
    fn rejects_empty_file() {
        let validator = SimplePptValidator::new(10);
        let result = validator.validate(&[], "pptx");
        assert_eq!(result, Err(PptValidationError::EmptyFile));
    }

    #[test]
    fn rejects_invalid_magic_bytes() {
        let validator = SimplePptValidator::new(10);
        let bytes = vec![0x00, 0x00, 0x00, 0x00];
        let result = validator.validate(&bytes, "pptx");
        assert_eq!(result, Err(PptValidationError::InvalidFormat));
    }

    #[test]
    fn rejects_file_too_large() {
        let validator = SimplePptValidator::new(1); // 1 MB
        let bytes = vec![0x50; 2 * 1024 * 1024]; // 2 MB
        let result = validator.validate(&bytes, "pptx");
        assert!(matches!(
            result,
            Err(PptValidationError::FileTooLarge { .. })
        ));
    }

    #[test]
    fn rejects_wrong_extension() {
        let validator = SimplePptValidator::new(10);
        let bytes = vec![0x50, 0x4B, 0x03, 0x04];
        let result = validator.validate(&bytes, "txt");
        assert_eq!(result, Err(PptValidationError::InvalidFormat));
    }
}
