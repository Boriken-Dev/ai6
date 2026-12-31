//! Stored Station rows: what is read from each and written back.
use crate::directorates::registry::store::{DEFAULT_LEASE, StationRecord, check_in_record};
use crate::directorates::registry::suite::{Store, backend_tests};

const FULL: &str = include_str!("fixtures/station-full.json");
const EXTRA: &str = include_str!("fixtures/station-extra.json");
const MALFORMED: &str = include_str!("fixtures/station-malformed.json");

fn a_stored_station_row_is_read_as_typed(store: &dyn Store) {
    let registry = store.handle();
    for (text, has_extra) in [(FULL, false), (EXTRA, true)] {
        registry.drop_station_row("hq", text);
        let records = registry.stations(DEFAULT_LEASE).unwrap();
        let [record] = records.as_slice() else {
            panic!("expected the stored Station row, got {records:?}");
        };
        let check_in = record.check_in();
        assert_eq!(check_in.common.capacity, 2);
        assert_eq!(check_in.common.roles, ["execution"]);
        assert_eq!(check_in.common.operations, ["G"]);
        assert_eq!(check_in.common.host.as_deref(), Some("h"));
        assert_eq!(check_in.models.len(), 1);
        assert_eq!(check_in.retirements.as_ref().unwrap()[0].agent, "008");
        assert_eq!(check_in.theaters.as_ref().unwrap()[0].id, "local");
        assert_eq!(
            check_in.resources.as_ref().unwrap().memory_available_mb,
            Some(1024)
        );
        assert_eq!(check_in.source_polls.as_ref().unwrap().len(), 1);
        assert_eq!(check_in.charges.len(), 1);
        assert_eq!(check_in.extras().len(), usize::from(has_extra));
        if has_extra {
            assert!(check_in.extras().contains_key("future_peer"));
        }
    }
    // A member of another type leaves the row out until its Station checks in again.
    registry.drop_station_row("hq", MALFORMED);
    assert!(registry.stations(DEFAULT_LEASE).unwrap().is_empty());
    let refused = serde_json::from_str::<StationRecord>(MALFORMED)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("capacity: "), "{refused}");
}

#[test]
fn a_fresh_typed_check_in_writes_the_version_one_fields() {
    let record: StationRecord = serde_json::from_str(FULL).unwrap();
    let bytes = check_in_record(
        record.station(),
        record.check_in().clone(),
        record.seen(),
        &Default::default(),
    )
    .unwrap();
    let written: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let captured: serde_json::Value = serde_json::from_str(FULL).unwrap();
    assert_eq!(written, captured);
}

backend_tests!(a_stored_station_row_is_read_as_typed);
