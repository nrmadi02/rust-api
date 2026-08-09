type DynError = Box<dyn std::error::Error + Send + Sync>;

/// Batas maksimum jumlah segment (range) yang boleh diberikan user (mirror merge max file count).
pub const MAX_PAGE_RANGES: usize = 50;

/// Inclusive 1-based page range (matches lopdf page numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRange {
    pub start: u32,
    pub end: u32,
}

impl PageRange {
    /// Normalized string representation (e.g. `"1-3"` or `"5"` for a single page).
    pub fn to_spec_string(&self) -> String {
        if self.start == self.end {
            self.start.to_string()
        } else {
            format!("{}-{}", self.start, self.end)
        }
    }
}

/// Satu bagian hasil split: satu PDF per range segment.
#[derive(Debug, Clone)]
pub struct SplitPdfPart {
    pub range: PageRange,
    pub bytes: Vec<u8>,
}

/// Splitter yang memisahkan satu PDF menjadi satu PDF per range yang diminta.
/// Ranges diharapkan sudah divalidasi (in bounds, start <= end). Mengembalikan
/// parts dalam urutan yang sama dengan `ranges`.
pub trait PdfSplitter: Send + Sync {
    fn split(&self, input: &[u8], ranges: &[PageRange]) -> Result<Vec<SplitPdfPart>, DynError>;
}

/// Parse spec ranges (comma-separated, 1-based inclusive) menjadi `Vec<PageRange>`.
/// Contoh: `"1-3,5,7-9"` → [(1,3), (5,5), (7,9)].
pub fn parse_page_ranges(spec: &str) -> Result<Vec<PageRange>, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("ranges cannot be empty".to_string());
    }

    let mut ranges = Vec::new();
    for segment in trimmed.split(',') {
        let segment = segment.trim();
        if segment.is_empty() {
            return Err(format!("empty range segment in '{}'", trimmed));
        }

        let range = if let Some((start, end)) = segment.split_once('-') {
            let start = parse_page_number(start, segment)?;
            let end = parse_page_number(end, segment)?;
            if start > end {
                return Err(format!("invalid range '{}': start must be <= end", segment));
            }
            PageRange { start, end }
        } else {
            let page = parse_page_number(segment, segment)?;
            PageRange {
                start: page,
                end: page,
            }
        };

        ranges.push(range);
    }

    Ok(ranges)
}

fn parse_page_number(s: &str, segment: &str) -> Result<u32, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err(format!("invalid range segment '{}'", segment));
    }
    let page = s
        .parse::<u32>()
        .map_err(|_| format!("invalid page number '{}' in range '{}'", s, segment))?;
    if page == 0 {
        return Err(format!("page numbers must be >= 1 in range '{}'", segment));
    }
    Ok(page)
}

/// Validate bahwa semua page dalam ranges <= page_count.
pub fn validate_ranges_against_page_count(
    ranges: &[PageRange],
    page_count: usize,
) -> Result<(), String> {
    let page_count = page_count as u32;
    for range in ranges {
        if range.end > page_count {
            return Err(format!(
                "page {} in range '{}' exceeds document page count ({})",
                range.end,
                range.to_spec_string(),
                page_count
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_segment_ranges() {
        let ranges = parse_page_ranges("1-3,5,7-9").expect("parse");
        assert_eq!(
            ranges,
            vec![
                PageRange { start: 1, end: 3 },
                PageRange { start: 5, end: 5 },
                PageRange { start: 7, end: 9 },
            ]
        );
    }

    #[test]
    fn parses_single_page_and_explicit_single() {
        assert_eq!(
            parse_page_ranges("10").expect("parse"),
            vec![PageRange { start: 10, end: 10 }]
        );
        assert_eq!(
            parse_page_ranges("2-2").expect("parse"),
            vec![PageRange { start: 2, end: 2 }]
        );
    }

    #[test]
    fn trims_whitespace() {
        let ranges = parse_page_ranges(" 1 - 3 , 5 ").expect("parse");
        assert_eq!(
            ranges,
            vec![
                PageRange { start: 1, end: 3 },
                PageRange { start: 5, end: 5 },
            ]
        );
    }

    #[test]
    fn rejects_empty_or_whitespace() {
        assert!(parse_page_ranges("").is_err());
        assert!(parse_page_ranges("   ").is_err());
    }

    #[test]
    fn rejects_malformed_segments() {
        assert!(parse_page_ranges("1-").is_err());
        assert!(parse_page_ranges("a-b").is_err());
        assert!(parse_page_ranges("3-1").is_err());
        assert!(parse_page_ranges("1,,2").is_err());
        assert!(parse_page_ranges("0").is_err(), "page 0 is not allowed");
        assert!(parse_page_ranges("-1").is_err());
    }

    #[test]
    fn validates_against_page_count() {
        let ranges = parse_page_ranges("1-3,5").expect("parse");
        assert!(validate_ranges_against_page_count(&ranges, 10).is_ok());
        assert!(validate_ranges_against_page_count(&ranges, 3).is_err());
    }

    #[test]
    fn to_spec_string_normalizes() {
        assert_eq!(PageRange { start: 1, end: 3 }.to_spec_string(), "1-3");
        assert_eq!(PageRange { start: 5, end: 5 }.to_spec_string(), "5");
    }
}
