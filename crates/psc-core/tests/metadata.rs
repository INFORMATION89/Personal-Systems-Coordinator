//! Round trips of wire records checked against their schemas in CI.

#![forbid(unsafe_code)]

use psc_adapter::DeletionRecord;
use psc_core::error::PscError;
use psc_core::metadata::{AppRegistryEntry, DeviceStatus, ReaderRequirement, WorkspaceMetadata};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn round_trip<T: DeserializeOwned + Serialize>(input: &str) -> Result<(), serde_json::Error> {
    let record = serde_json::from_str::<T>(input)?;
    let original = serde_json::from_str::<Value>(input)?;
    let serialized = serde_json::to_string(&record)?;
    assert_eq!(serde_json::from_str::<Value>(&serialized)?, original);
    Ok(())
}

#[test]
fn schema_samples_round_trip() -> Result<(), serde_json::Error> {
    round_trip::<WorkspaceMetadata>(include_str!("data/workspace.json"))?;
    round_trip::<AppRegistryEntry>(include_str!("data/app-registry.json"))?;
    round_trip::<DeviceStatus>(include_str!("data/device-status.json"))?;
    round_trip::<DeletionRecord>(include_str!("data/tombstone.json"))
}

#[test]
fn editing_a_known_field_preserves_nested_unknown_fields() -> Result<(), serde_json::Error> {
    let input = include_str!("data/app-registry.json");
    let mut original = serde_json::from_str::<Value>(input)?;
    let mut entry = serde_json::from_str::<AppRegistryEntry>(input)?;
    entry.display_name = "Renamed app".into();
    original["display_name"] = json!("Renamed app");
    let serialized = serde_json::to_string(&entry)?;
    assert_eq!(serde_json::from_str::<Value>(&serialized)?, original);
    Ok(())
}

#[test]
fn minimum_reader_is_checked_even_if_a_future_file_changes_known_fields()
-> Result<(), serde_json::Error> {
    let input = r#"{"min_reader_format": 2, "workspace_id": {"new_type": true}}"#;
    let requirement: ReaderRequirement = serde_json::from_str(input)?;
    assert_eq!(
        requirement.check(1),
        Err(PscError::UpdateRequired {
            found_format: 2,
            supported_format: 1,
        })
    );
    assert_eq!(requirement.check(2), Ok(()));
    assert!(serde_json::from_str::<ReaderRequirement>(r#"{"min_reader_format":0}"#).is_err());
    Ok(())
}

#[test]
fn required_fields_do_not_silently_default() {
    assert!(serde_json::from_str::<WorkspaceMetadata>("{}").is_err());
    assert!(serde_json::from_str::<AppRegistryEntry>("{}").is_err());
    assert!(serde_json::from_str::<DeviceStatus>("{}").is_err());
    assert!(serde_json::from_str::<DeletionRecord>("{}").is_err());
}
