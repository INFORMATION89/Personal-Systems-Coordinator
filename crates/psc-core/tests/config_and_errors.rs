//! Configuration and structured-error contracts.

#![forbid(unsafe_code)]

#[cfg(any(unix, windows))]
use psc_adapter::AdapterError;
use psc_core::config::{HostConfig, Settings};
use psc_core::error::PscError;
#[cfg(any(unix, windows))]
use psc_core::sync::SyncError;
#[cfg(any(unix, windows))]
use psc_state::StateError;
use serde_json::json;

fn host_config() -> HostConfig {
    HostConfig {
        app_id: "commonplace".into(),
        app_display_name: "Commonplace".into(),
        app_folder_name: "Commonplace".into(),
        app_format: 1,
        app_version: "1.0.0".into(),
        device_label: "Test device".into(),
        local_folder: "content".into(),
        data_dir: "data".into(),
        provider_client_ids: Default::default(),
        settings: Settings::default(),
    }
}

#[test]
fn validates_required_host_fields() {
    let mut config = host_config();
    assert_eq!(config.validate(), Ok(()));
    config.app_id = "Commonplace".into();
    assert_eq!(
        config.validate(),
        Err(PscError::InvalidConfig {
            field: "app_id".into()
        })
    );
    config.app_id = "commonplace".into();
    for invalid in [
        "PSC",
        "pSc",
        "",
        "..",
        "other/file",
        "other\\file",
        "C:other",
    ] {
        config.app_folder_name = invalid.into();
        assert_eq!(
            config.validate(),
            Err(PscError::InvalidConfig {
                field: "app_folder_name".into()
            })
        );
    }
}

#[test]
fn host_limits_reject_zero_bytes_with_stable_field_names() {
    let mut config = host_config();
    config.settings.github_max_file_size_bytes = 0;
    assert_eq!(
        config.validate(),
        Err(PscError::invalid("github_max_file_size_bytes"))
    );

    config.settings.max_file_size_bytes = 0;
    assert_eq!(
        config.validate(),
        Err(PscError::invalid("max_file_size_bytes"))
    );
}

#[test]
fn github_uses_the_lower_of_the_two_configured_size_limits() {
    let mut settings = Settings::default();
    assert_eq!(settings.max_file_size_bytes, 52_428_800);
    assert_eq!(settings.github_file_size_limit_bytes(), 30_000_000);
    settings.max_file_size_bytes = 10_000_000;
    assert_eq!(settings.github_file_size_limit_bytes(), 10_000_000);
}

#[test]
fn errors_use_stable_codes_and_machine_readable_fields() -> Result<(), serde_json::Error> {
    let error = PscError::RateLimited {
        retry_after_seconds: Some(12),
    };
    let encoded = serde_json::to_value(&error)?;
    assert_eq!(
        encoded,
        json!({"code": "rate_limited", "retry_after_seconds": 12})
    );
    assert_eq!(serde_json::from_value::<PscError>(encoded)?, error);
    assert_eq!(
        serde_json::to_value(PscError::ProviderError { http_status: None })?,
        json!({"code": "provider_error"})
    );
    assert_eq!(
        serde_json::to_value(PscError::Cancelled)?,
        json!({"code": "cancelled"})
    );
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn sync_errors_preserve_actionable_safety_codes() -> Result<(), serde_json::Error> {
    for (internal, expected, code) in [
        (
            SyncError::Adapter(AdapterError::GuardUnavailable),
            PscError::GuardUnavailable,
            "guard_unavailable",
        ),
        (
            SyncError::State(StateError::WrongScope),
            PscError::WrongScope,
            "wrong_scope",
        ),
        (
            SyncError::State(StateError::PendingRecovery),
            PscError::PendingRecovery,
            "pending_recovery",
        ),
    ] {
        let public = PscError::from(&internal);
        assert_eq!(public, expected);
        assert_eq!(public.to_string(), code);
        assert_eq!(serde_json::to_value(public)?, json!({ "code": code }));
    }
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn sync_errors_preserve_retry_details_and_hide_internal_failures() {
    assert_eq!(
        PscError::from(&SyncError::Adapter(AdapterError::RateLimited {
            retry_after_seconds: Some(15),
        })),
        PscError::RateLimited {
            retry_after_seconds: Some(15),
        }
    );
    for internal in [
        SyncError::Adapter(AdapterError::PreconditionFailed),
        SyncError::State(StateError::PendingOperationChanged),
        SyncError::ContentMismatch,
    ] {
        assert_eq!(PscError::from(&internal), PscError::StorageError);
    }
}
