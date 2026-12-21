use super::*;

#[test]
fn a_template_reads_its_segments_percent_decoded() {
    let (values, literal) = matches(
        "/v1/user/roster/{kind}/{id}",
        "/v1/user/roster/agents/007%2F..%2Fx",
    )
    .unwrap();
    assert_eq!(values, ["agents", "007/../x"]);
    assert_eq!(literal, [true, true, true, false, false]);
    assert!(matches("/v1/a/{x}", "/v1/a").is_none());
    assert!(matches("/v1/a/{x}", "/v1/a/b/c").is_none());
    assert!(matches("/v1/a/{x}", "/v1/a/").is_none());
    assert!(matches("/v1/a/{x}", "/v1/a/%FF").is_none());
}

#[test]
fn the_more_specific_template_wins() {
    let (_, fixed) = matches("/v1/reports/clearances", "/v1/reports/clearances").unwrap();
    let (_, open) = matches("/v1/reports/{id}", "/v1/reports/clearances").unwrap();
    assert!(fixed > open);
}
