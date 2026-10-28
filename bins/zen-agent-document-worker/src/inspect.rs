use crate::contract::{WorkerError, WorkerResult};
pub fn pdf_body_text(text: &str, page_count: u16) -> WorkerResult<String> {
    // Poppler inserts the fixed template's footer into a paragraph crossing pages.
    // Validate every numbered page, then remove only that page's final footer line.
    let mut pages = text.split('\u{c}').collect::<Vec<_>>();
    if pages.last().is_some_and(|page| page.trim().is_empty()) {
        pages.pop();
    }
    if !(1..=20).contains(&page_count) || pages.len() != usize::from(page_count) {
        return Err(WorkerError::PdfExportFailed);
    }
    let mut body = String::new();
    for (index, page) in pages.iter().enumerate() {
        let mut lines = page
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>();
        if lines.pop().map(str::trim) != Some((index + 1).to_string().as_str()) {
            return Err(WorkerError::PdfExportFailed);
        }
        for line in lines {
            body.extend(line.chars().filter(|c| !c.is_whitespace()));
        }
    }
    Ok(body)
}
pub fn pdf_metadata(text: &str) -> WorkerResult<u16> {
    let field = |key: &str| -> WorkerResult<&str> {
        let values = text
            .lines()
            .filter_map(|line| line.strip_prefix(key))
            .map(str::trim)
            .collect::<Vec<_>>();
        if values.len() != 1 {
            return Err(WorkerError::PdfExportFailed);
        }
        Ok(values[0])
    };
    let pages = field("Pages:")?
        .parse::<u16>()
        .map_err(|_| WorkerError::PdfExportFailed)?;
    if !(1..=20).contains(&pages)
        || field("Encrypted:")? != "no"
        || field("Form:")? != "none"
        || field("JavaScript:")? != "no"
        || field("Page rot:")? != "0"
    {
        return Err(WorkerError::PdfExportFailed);
    }
    let paper = field("Page size:")?;
    if !paper.ends_with(" pts (A4)") {
        return Err(WorkerError::PdfExportFailed);
    }
    let sizes = paper.split_whitespace().collect::<Vec<_>>();
    if sizes.len() != 5 || sizes[1] != "x" {
        return Err(WorkerError::PdfExportFailed);
    }
    let width = sizes[0]
        .parse::<f64>()
        .map_err(|_| WorkerError::PdfExportFailed)?;
    let height = sizes[2]
        .parse::<f64>()
        .map_err(|_| WorkerError::PdfExportFailed)?;
    if !width.is_finite()
        || !height.is_finite()
        || (width - 595.276).abs() > 0.02
        || (height - 841.89).abs() > 0.02
    {
        return Err(WorkerError::PdfExportFailed);
    }
    Ok(pages)
}
pub fn font_report(text: &str) -> WorkerResult<()> {
    let mut count = 0;
    for line in text.lines().skip(2).filter(|line| !line.trim().is_empty()) {
        let f = line.split_whitespace().collect::<Vec<_>>();
        if f.len() < 9 {
            return Err(WorkerError::PdfExportFailed);
        }
        let name = f[0].split_once('+').map(|(_, name)| name).unwrap_or(f[0]);
        if !matches!(
            name,
            "NotoSansCJKsc-Regular-Identity-H" | "NotoSansCJKsc-Bold-Identity-H"
        ) || f[f.len() - 5] != "yes"
            || f[f.len() - 3] != "yes"
        {
            return Err(WorkerError::PdfExportFailed);
        }
        count += 1;
    }
    if count == 0 {
        return Err(WorkerError::PdfExportFailed);
    }
    Ok(())
}
pub fn png_dimensions(bytes: &[u8]) -> WorkerResult<(u32, u32)> {
    let invalid = || WorkerError::PdfRenderFailed;
    if bytes.len() > 1048576 || !bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82") {
        return Err(invalid());
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits {
        bytes: 16 * 1024 * 1024,
    });
    let mut reader = decoder.read_info().map_err(|_| invalid())?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    if width == 0
        || height == 0
        || width.max(height) > 1600
        || info.animation_control.is_some()
        || info.bit_depth != png::BitDepth::Eight
        || !matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
    {
        return Err(invalid());
    }
    let mut pixels = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut pixels).map_err(|_| invalid())?;
    reader.finish().map_err(|_| invalid())?;
    Ok((width, height))
}
