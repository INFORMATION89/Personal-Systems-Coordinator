//! Compatibility checks for the consolidated tombstone wire record.

#![forbid(unsafe_code)]

use psc_adapter::DeletionRecord;
use serde_json::json;

#[test]
fn tombstone_wire_roundtrip() -> Result<(), serde_json::Error> {
    let wire = json!({
        "path": "notes/example.md",
        "content_hash": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "deleted_at": "2026-12-06T12:00:00Z",
        "future_metadata": { "flags": [true, false], "version": 2 }
    });
    let record = serde_json::from_value::<DeletionRecord>(wire.clone())?
        .from_device("123e4567-e89b-42d3-a456-426614174000");
    assert_eq!(record.device_id, "123e4567-e89b-42d3-a456-426614174000");
    assert_eq!(serde_json::to_value(&record)?, wire);
    Ok(())
}
