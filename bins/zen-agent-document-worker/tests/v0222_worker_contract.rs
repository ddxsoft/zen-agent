mod support;
use zen_agent_document_worker::{contract::*, inspect::*};

#[test]
fn page_footers_do_not_break_body_verification_across_pages() {
    let text = "中文标题\n段落前半\n\n1\n\n\u{c}段落后半\n\n2\n\n\u{c}";
    assert_eq!(pdf_body_text(text, 2).unwrap(), "中文标题段落前半段落后半");
    assert!(pdf_body_text(text, 3).is_err());
    assert!(pdf_body_text(&text.replace("\n2\n", "\n7\n"), 2).is_err());
}

#[test]
fn strict_bounded_report_input_preserves_code_like_text_as_data() {
    let original = support::input();
    let loaded = read_input(&serde_json::to_vec(&original).unwrap()).unwrap();
    assert!(loaded.report_json.contains("#read"));
    assert_eq!(loaded.report_json, original.report_json);
    for raw in [b"{}".to_vec(), b"not JSON".to_vec(), vec![b' '; 65537]] {
        assert_eq!(read_input(&raw).unwrap_err(), WorkerError::InvalidInput);
    }
    let mut value = serde_json::to_value(original).unwrap();
    value["command"] = serde_json::json!("sh");
    assert!(read_input(&serde_json::to_vec(&value).unwrap()).is_err());
}
#[test]
fn pdf_inspection_rejects_encryption_active_content_page_excess_and_wrong_paper() {
    let valid="Pages: 2\nEncrypted: no\nForm: none\nJavaScript: no\nPage size: 595.276 x 841.89 pts (A4)\nPage rot: 0\n";
    assert_eq!(pdf_metadata(valid).unwrap(), 2);
    for bad in [
        valid.replace("Pages: 2", "Pages: 21"),
        valid.replace("Encrypted: no", "Encrypted: yes"),
        valid.replace("JavaScript: no", "JavaScript: yes"),
        valid.replace("Form: none", "Form: AcroForm"),
        valid.replace("(A4)", "(Letter)"),
        valid.replace("Page rot: 0", "Page rot: 90"),
    ] {
        assert!(pdf_metadata(&bad).is_err());
    }
}
#[test]
fn fonts_must_be_expected_embedded_and_unicode_mapped() {
    let valid="name type encoding emb sub uni object ID\n---- ---- ---- --- --- --- ---- --\nABCDEF+NotoSansCJKsc-Regular-Identity-H CID Type 0C Identity-H yes yes yes 34 0\n";
    assert!(font_report(valid).is_ok());
    for bad in [
        valid.replace("yes yes yes", "no yes yes"),
        valid.replace("yes yes yes", "yes yes no"),
        valid.replace("NotoSansCJKsc-Regular", "OtherFont"),
        "name\n---\n".into(),
    ] {
        assert!(font_report(&bad).is_err());
    }
}
#[test]
fn png_must_fully_decode_and_remain_bounded() {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255, 255, 255]).unwrap();
    }
    assert_eq!(png_dimensions(&bytes).unwrap(), (1, 1));
    let mut corrupt = bytes.clone();
    let data = corrupt.windows(4).position(|w| w == b"IDAT").unwrap();
    corrupt[data + 5] ^= 1;
    assert!(png_dimensions(&corrupt).is_err());
    bytes.truncate(bytes.len() - 5);
    assert!(png_dimensions(&bytes).is_err());
    assert!(png_dimensions(b"fake PNG").is_err());
}
