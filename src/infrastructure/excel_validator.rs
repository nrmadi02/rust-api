use crate::domain::excel_validator::{
    ExcelFormat, ExcelInfo, ExcelValidationError, ExcelValidator,
};

pub struct SimpleExcelValidator {
    max_upload_size_mb: u64,
}

impl SimpleExcelValidator {
    pub fn new(max_upload_size_mb: u64) -> Self {
        Self { max_upload_size_mb }
    }
}

impl ExcelValidator for SimpleExcelValidator {
    fn validate(&self, bytes: &[u8], extension: &str) -> Result<ExcelInfo, ExcelValidationError> {
        if bytes.is_empty() {
            return Err(ExcelValidationError::EmptyFile);
        }

        let file_size_bytes = bytes.len() as u64;
        let max_bytes = self.max_upload_size_mb * 1024 * 1024;

        if file_size_bytes > max_bytes {
            return Err(ExcelValidationError::FileTooLarge {
                max_mb: self.max_upload_size_mb,
                actual_bytes: file_size_bytes,
            });
        }

        let ext_lower = extension.to_lowercase();
        let format = match ext_lower.as_str() {
            "xlsx" => {
                if !is_zip_magic(bytes) {
                    return Err(ExcelValidationError::InvalidFormat);
                }
                if !ooxml_has_entry(bytes, "xl/workbook.xml") {
                    return Err(ExcelValidationError::InvalidFormat);
                }
                ExcelFormat::Xlsx
            }
            "xls" => {
                if !is_ole_magic(bytes) {
                    return Err(ExcelValidationError::InvalidFormat);
                }
                ExcelFormat::Xls
            }
            _ => return Err(ExcelValidationError::InvalidFormat),
        };

        Ok(ExcelInfo {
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
    fn accepts_valid_xlsx() {
        let validator = SimpleExcelValidator::new(10);
        let xlsx = build_zip(&[("xl/workbook.xml", b"<wb/>"), ("[Content_Types].xml", b"<ct/>")]);
        let result = validator.validate(&xlsx, "xlsx");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().file_format, ExcelFormat::Xlsx);
    }

    #[test]
    fn rejects_zip_without_xlsx_entry() {
        // Genuine ZIP but not an xlsx (missing xl/workbook.xml). Catches cross-format bypass.
        let validator = SimpleExcelValidator::new(10);
        let fake = build_zip(&[("word/document.xml", b"<doc/>")]);
        let result = validator.validate(&fake, "xlsx");
        assert_eq!(result, Err(ExcelValidationError::InvalidFormat));
    }

    #[test]
    fn accepts_valid_xls_magic() {
        let validator = SimpleExcelValidator::new(10);
        let bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        let result = validator.validate(&bytes, "xls");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().file_format, ExcelFormat::Xls);
    }

    #[test]
    fn rejects_empty_file() {
        let validator = SimpleExcelValidator::new(10);
        let result = validator.validate(&[], "xlsx");
        assert_eq!(result, Err(ExcelValidationError::EmptyFile));
    }

    #[test]
    fn rejects_invalid_magic_bytes() {
        let validator = SimpleExcelValidator::new(10);
        let bytes = vec![0x00, 0x00, 0x00, 0x00];
        let result = validator.validate(&bytes, "xlsx");
        assert_eq!(result, Err(ExcelValidationError::InvalidFormat));
    }

    #[test]
    fn rejects_file_too_large() {
        let validator = SimpleExcelValidator::new(1); // 1 MB
        let bytes = vec![0x50; 2 * 1024 * 1024]; // 2 MB
        let result = validator.validate(&bytes, "xlsx");
        assert!(matches!(
            result,
            Err(ExcelValidationError::FileTooLarge { .. })
        ));
    }

    #[test]
    fn rejects_wrong_extension() {
        let validator = SimpleExcelValidator::new(10);
        let bytes = vec![0x50, 0x4B, 0x03, 0x04];
        let result = validator.validate(&bytes, "txt");
        assert_eq!(result, Err(ExcelValidationError::InvalidFormat));
    }
}
