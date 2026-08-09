use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

pub fn minimal_valid_pdf() -> Vec<u8> {
    create_pdf_with_pages(1)
}

pub fn create_pdf_with_pages(page_count: usize) -> Vec<u8> {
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
    doc.save_to(&mut buffer).expect("failed to serialize pdf");
    buffer
}

pub fn create_sized_pdf(target_bytes: usize) -> Vec<u8> {
    let mut pages = 1usize;

    loop {
        let bytes = create_pdf_with_pages(pages);
        if bytes.len() >= target_bytes || pages >= 2_000 {
            return bytes;
        }
        pages = pages.saturating_mul(2).max(pages + 25);
    }
}

pub fn not_a_pdf_bytes() -> Vec<u8> {
    b"This is plain text, not a PDF".to_vec()
}

pub fn corrupt_pdf_bytes() -> Vec<u8> {
    b"%PDF-1.4\nthis structure is intentionally broken".to_vec()
}

pub fn minimal_valid_xlsx() -> Vec<u8> {
    minimal_office_zip("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml")
}

pub fn minimal_valid_pptx() -> Vec<u8> {
    minimal_office_zip(
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
    )
}

fn minimal_office_zip(content_type: &str) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut buffer = Vec::new();
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut buffer));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    writer
        .start_file("[Content_Types].xml", options)
        .expect("start content types");
    writer
        .write_all(
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
                 <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
                 <Default Extension=\"xml\" ContentType=\"{content_type}\"/>\
                 </Types>"
            )
            .as_bytes(),
        )
        .expect("write content types");

    writer.finish().expect("finish zip");
    buffer
}

pub fn multipart_pdf_body(filename: &str, pdf_bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/pdf\r\n\r\n");
    body.extend_from_slice(pdf_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn multipart_extract_pdf_text_body(filename: &str, pdf_bytes: &[u8]) -> (String, Vec<u8>) {
    multipart_pdf_body(filename, pdf_bytes)
}

pub fn multipart_compress_pdf_body(
    filename: &str,
    pdf_bytes: &[u8],
    level: &str,
) -> (String, Vec<u8>) {
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/pdf\r\n\r\n");
    body.extend_from_slice(pdf_bytes);
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"level\"\r\n\r\n");
    body.extend_from_slice(level.as_bytes());
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn multipart_split_pdf_body(
    filename: &str,
    pdf_bytes: &[u8],
    ranges: &str,
) -> (String, Vec<u8>) {
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/pdf\r\n\r\n");
    body.extend_from_slice(pdf_bytes);
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"ranges\"\r\n\r\n");
    body.extend_from_slice(ranges.as_bytes());
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn multipart_xlsx_body(filename: &str, xlsx_bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(
        b"Content-Type: application/vnd.openxmlformats-officedocument.spreadsheetml.sheet\r\n\r\n",
    );
    body.extend_from_slice(xlsx_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn multipart_pptx_body(filename: &str, pptx_bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(
        b"Content-Type: application/vnd.openxmlformats-officedocument.presentationml.presentation\r\n\r\n",
    );
    body.extend_from_slice(pptx_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn multipart_merge_pdf_body(
    filenames: &[&str],
    pdf_bytes_list: &[&[u8]],
    order: Option<&str>,
) -> (String, Vec<u8>) {
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();

    for (filename, pdf_bytes) in filenames.iter().zip(pdf_bytes_list.iter()) {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(b"Content-Type: application/pdf\r\n\r\n");
        body.extend_from_slice(pdf_bytes);
        body.extend_from_slice(b"\r\n");
    }

    if let Some(order) = order {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"order\"\r\n\r\n");
        body.extend_from_slice(order.as_bytes());
        body.extend_from_slice(b"\r\n");
    }

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn minimal_png_bytes() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([255, 0, 0]));
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .expect("failed to encode png");
    buf
}

pub fn minimal_jpeg_bytes() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([0, 255, 0]));
    let mut buf = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut buf),
        image::ImageFormat::Jpeg,
    )
    .expect("failed to encode jpeg");
    buf
}

pub fn minimal_docx_bytes() -> Vec<u8> {
    let mut bytes = vec![0x50, 0x4B, 0x03, 0x04];
    bytes.extend_from_slice(b"mock-docx-payload");
    bytes
}

pub fn minimal_doc_bytes() -> Vec<u8> {
    let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    bytes.extend_from_slice(b"mock-doc-payload");
    bytes
}

pub fn multipart_images_body(
    files: &[(String, &[u8])],
    order: Option<&[usize]>,
) -> (String, Vec<u8>) {
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();

    for (filename, bytes) in files {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(b"Content-Type: image/png\r\n\r\n");
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }

    if let Some(indices) = order {
        let joined = indices
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"order\"\r\n\r\n");
        body.extend_from_slice(joined.as_bytes());
        body.extend_from_slice(b"\r\n");
    }

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}
