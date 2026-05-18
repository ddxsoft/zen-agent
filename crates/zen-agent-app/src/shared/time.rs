use anyhow::Result;
use time::OffsetDateTime;

pub fn format_optional_timestamp(value: Option<OffsetDateTime>) -> String {
    value
        .map(format_rfc3339)
        .transpose()
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn format_rfc3339(value: OffsetDateTime) -> Result<String> {
    Ok(value.format(&time::format_description::well_known::Rfc3339)?)
}

pub fn parse_optional_rfc3339(value: Option<&str>) -> Option<OffsetDateTime> {
    value.and_then(|value| {
        OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339).ok()
    })
}
