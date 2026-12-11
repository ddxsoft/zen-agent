use time::{macros::datetime, OffsetDateTime};
use zen_agent_domain::{classify_web_source, web_source_age_days, WebSourceClass::*};

#[test]
fn classifies_explicit_sources_at_dns_label_boundaries() {
    for (host, category) in [
        ("WWW.NASA.GOV.", Official),
        ("data.gov.uk", Official),
        ("www.europarl.europa.eu", Official),
        ("docs.rs", Documentation),
        ("DOCS.PYTHON.ORG.", Documentation),
        ("docs.example.org", Documentation),
        ("github.com", Code),
        ("gitlab.com", Code),
        ("arxiv.org", Academic),
        ("journals.plos.org", Academic),
        ("reuters.com", News),
        ("bbc.co.uk", News),
        ("stackoverflow.com", Community),
        ("www.reddit.com", Community),
        ("notgov.example.com", Other),
        ("notgov.uk", Other),
        ("nasagov.com", Other),
        ("nasa.gov.example.org", Other),
        ("unknown.example.org", Other),
        ("127.0.0.1", Other),
    ] {
        assert_eq!(classify_web_source(host), category, "{host}");
    }
}

#[test]
fn age_uses_utc_calendar_days_and_ignores_invalid_or_future_dates() {
    let now: OffsetDateTime = datetime!(2026-12-11 00:05 UTC);
    for (date, expected) in [
        (Some("2026-12-11"), Some(0)),
        (Some("2026-12-10"), Some(1)),
        (Some("2026-12-11T00:30:00+02:00"), Some(1)),
        (Some("2026-12-10T23:15:00-02:00"), None),
        (Some("Thu, 10 Dec 2026 23:00:00 GMT"), Some(1)),
        (Some("2026-12-12"), None),
        (Some("2026-02-30"), None),
        (Some("unknown"), None),
        (None, None),
    ] {
        assert_eq!(web_source_age_days(date, now), expected, "{date:?}");
    }
}
