use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::json;

use super::adapter::blob_id;
use super::*;

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub(super) const ROOT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SUBTREE: &str = "cccccccccccccccccccccccccccccccccccccccc";
const PREVIOUS: &str = "dddddddddddddddddddddddddddddddddddddddd";
const BLOB: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

pub(super) struct Recorded(Mutex<VecDeque<(String, StatusCode, String)>>);

impl Recorded {
    pub(super) fn new(responses: impl IntoIterator<Item = (String, StatusCode, String)>) -> Self {
        Self(Mutex::new(responses.into_iter().collect()))
    }

    pub(super) fn complete(&self) -> Result<(), RepositoryError> {
        assert!(
            self.0
                .lock()
                .map_err(|_| RepositoryError::Incomplete)?
                .is_empty()
        );
        Ok(())
    }
}

impl Transport for Recorded {
    async fn send(
        &self,
        request: Request,
        _: u64,
    ) -> Result<(StatusCode, Vec<u8>), RepositoryError> {
        let (path, status, body) = self
            .0
            .lock()
            .map_err(|_| RepositoryError::Incomplete)?
            .pop_front()
            .ok_or(RepositoryError::Incomplete)?;
        let query = request
            .url()
            .query()
            .map_or(String::new(), |query| format!("?{query}"));
        assert_eq!(format!("{}{query}", request.url().path()), path);
        assert_eq!(request.method(), Method::GET);
        assert_eq!(
            request.headers().get(header::CACHE_CONTROL),
            Some(&HeaderValue::from_static("no-cache"))
        );
        assert!(request.headers()[header::AUTHORIZATION].is_sensitive());
        Ok((status, body.into_bytes()))
    }
}

pub(super) fn selected() -> Result<Repository, RepositoryError> {
    selected_with_tree_requests(10)
}

fn selected_with_tree_requests(max_tree_requests: u32) -> Result<Repository, RepositoryError> {
    selected_with(max_tree_requests, 0)
}

pub(super) fn selected_with(
    max_tree_requests: u32,
    max_inline_bytes: u64,
) -> Result<Repository, RepositoryError> {
    Repository::new(
        RepositoryConfig {
            owner: "sample-owner".into(),
            name: "sample-notes".into(),
            branch: "devices/sample".into(),
            user_agent: "PSC synthetic tests".into(),
            max_response_bytes: 100_000,
            max_file_bytes: 64_000,
            max_tree_requests,
            max_inline_bytes,
        },
        "synthetic-credential",
    )
}

pub(super) fn response(path: &str, content: &str) -> (String, StatusCode, String) {
    (
        format!("/repos/sample-owner/sample-notes{path}"),
        StatusCode::OK,
        content.into(),
    )
}

pub(super) fn start_snapshot() -> [(String, StatusCode, String); 3] {
    [
        response("", include_str!("fixtures/private-repository.json")),
        response(
            "/git/ref/heads/devices/sample",
            &json!({
                "ref": "refs/heads/devices/sample", "object": {"sha":HEAD}
            })
            .to_string(),
        ),
        response(
            &format!("/git/commits/{HEAD}"),
            &json!({
                "sha":HEAD, "tree":{"sha":ROOT}
            })
            .to_string(),
        ),
    ]
}

#[tokio::test]
async fn a_truncated_tree_is_replaced_by_a_complete_walk_at_the_pinned_revision()
-> Result<(), RepositoryError> {
    let transport = Recorded::new(start_snapshot().into_iter().chain([
        response(
            &format!("/git/trees/{ROOT}?recursive=1"),
            include_str!("fixtures/truncated-root.json"),
        ),
        response(
            &format!("/git/trees/{ROOT}"),
            include_str!("fixtures/root.json"),
        ),
        response(
            &format!("/git/trees/{SUBTREE}"),
            include_str!("fixtures/notes.json"),
        ),
    ]));
    let snapshot = selected()?.snapshot(&transport).await?;
    assert_eq!(snapshot.commit, HEAD);
    assert_eq!(snapshot.tree, ROOT);
    assert_eq!(
        snapshot
            .files
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["README.md", "notes/note.md"]
    );
    assert_eq!(snapshot.files["notes/note.md"].sha, BLOB);
    assert_eq!(
        snapshot.unavailable,
        BTreeSet::from(["notes/link.md".into()])
    );
    transport.complete()
}

#[tokio::test]
async fn a_truncated_tree_walk_stops_at_the_configured_request_cap() -> Result<(), RepositoryError>
{
    // The recorded transport has no reply for the subtree, so a request beyond the cap
    // would fail differently from `Incomplete`.
    let transport = Recorded::new(start_snapshot().into_iter().chain([
        response(
            &format!("/git/trees/{ROOT}?recursive=1"),
            include_str!("fixtures/truncated-root.json"),
        ),
        response(
            &format!("/git/trees/{ROOT}"),
            include_str!("fixtures/root.json"),
        ),
    ]));
    assert_eq!(
        selected_with_tree_requests(1)?.snapshot(&transport).await,
        Err(RepositoryError::Incomplete)
    );
    transport.complete()
}

#[test]
fn a_zero_tree_request_cap_is_a_configuration_error() {
    assert!(matches!(
        selected_with_tree_requests(0),
        Err(RepositoryError::Configuration)
    ));
}

#[tokio::test]
async fn an_incomplete_subtree_cannot_become_a_snapshot() -> Result<(), RepositoryError> {
    let transport = Recorded::new(
        start_snapshot().into_iter().chain([
            response(
                &format!("/git/trees/{ROOT}?recursive=1"),
                include_str!("fixtures/truncated-root.json"),
            ),
            response(
                &format!("/git/trees/{ROOT}"),
                include_str!("fixtures/root.json"),
            ),
            response(
                &format!("/git/trees/{SUBTREE}"),
                &json!({
                    "sha":SUBTREE,"truncated":true,"tree":[]
                })
                .to_string(),
            ),
        ]),
    );
    assert_eq!(
        selected()?.snapshot(&transport).await,
        Err(RepositoryError::Incomplete)
    );
    transport.complete()
}

#[tokio::test]
async fn duplicate_git_tree_entries_are_rejected_before_a_snapshot_is_used()
-> Result<(), RepositoryError> {
    let repository = selected()?;
    let duplicate = json!({
        "path": "notes/entry.md", "mode": "100644", "type": "blob", "sha": BLOB,
    });
    let network = Recorded::new(
        start_snapshot().into_iter().chain([response(
            &format!("/git/trees/{ROOT}?recursive=1"),
            &json!({"sha": ROOT, "truncated": false, "tree": [duplicate.clone(), duplicate]})
                .to_string(),
        )]),
    );
    assert!(matches!(
        repository.snapshot(&network).await,
        Err(RepositoryError::Incomplete)
    ));
    network.complete()
}

#[tokio::test]
async fn public_or_read_only_repositories_never_get_a_branch_read() -> Result<(), RepositoryError> {
    for body in [
        r#"{"id":1700,"private":false,"permissions":{"push":true}}"#,
        r#"{"id":1700,"private":true,"permissions":{"push":false}}"#,
        r#"{"id":1700,"private":true}"#,
    ] {
        let transport = Recorded::new([response("", body)]);
        assert_eq!(
            selected()?.snapshot(&transport).await,
            Err(RepositoryError::RepositoryNotWritablePrivate)
        );
        transport.complete()?;
    }
    Ok(())
}

#[tokio::test]
async fn a_capped_or_non_descendant_comparison_requires_a_full_walk() -> Result<(), RepositoryError>
{
    let repo = selected()?;
    for (files, status) in [
        (
            (0..COMPARE_FILE_LIMIT)
                .map(|i| json!({"filename":format!("notes/{i}.md"),"status":"modified"}))
                .collect::<Vec<_>>(),
            "ahead",
        ),
        (vec![], "diverged"),
        (
            vec![json!({"filename":"renamed.md","status":"renamed"})],
            "ahead",
        ),
    ] {
        let transport = Recorded::new([response(&format!("/compare/{PREVIOUS}...{HEAD}"), &json!({
            "status":status, "base_commit":{"sha":PREVIOUS}, "merge_base_commit":{"sha":PREVIOUS}, "files":files
        }).to_string())]);
        assert_eq!(
            repo.changed_paths(&transport, PREVIOUS, HEAD).await?,
            ChangeSet::FullSnapshotRequired
        );
        transport.complete()?;
    }
    let transport = Recorded::new([response(
        &format!("/compare/{PREVIOUS}...{HEAD}"),
        &json!({
            "status":"ahead", "base_commit":{"sha":PREVIOUS}, "merge_base_commit":{"sha":PREVIOUS},
            "files":[{"filename":"renamed.md","status":"renamed","previous_filename":"old.md"}]
        })
        .to_string(),
    )]);
    assert_eq!(
        repo.changed_paths(&transport, PREVIOUS, HEAD).await?,
        ChangeSet::Paths(BTreeSet::from(["renamed.md".into(), "old.md".into()])),
    );
    transport.complete()
}

#[tokio::test]
async fn reads_wrapped_blob_content_and_rejects_oversized_content() -> Result<(), RepositoryError> {
    let repo = selected()?;
    let path = format!("/git/blobs/{BLOB}");
    let bytes =
        json!({"sha":BLOB,"size":4,"encoding":"base64","content":"bm90\nZQ==\n"}).to_string();
    let transport = Recorded::new([response(&path, &bytes), response(&path, &bytes)]);
    assert_eq!(repo.read_blob(&transport, BLOB, 4).await?, b"note");
    assert_eq!(
        repo.read_blob(&transport, BLOB, 3).await,
        Err(RepositoryError::BlobTooLarge)
    );
    transport.complete()
}

struct Exchange {
    method: Method,
    path: String,
    body: Option<serde_json::Value>,
    status: StatusCode,
    response: serde_json::Value,
}

struct Batch(Mutex<VecDeque<Exchange>>);

impl Transport for Batch {
    async fn send(
        &self,
        request: Request,
        _: u64,
    ) -> Result<(StatusCode, Vec<u8>), RepositoryError> {
        let expected = self
            .0
            .lock()
            .map_err(|_| RepositoryError::Incomplete)?
            .pop_front()
            .ok_or(RepositoryError::Incomplete)?;
        assert_eq!(request.method(), &expected.method);
        let query = request
            .url()
            .query()
            .map_or(String::new(), |query| format!("?{query}"));
        assert_eq!(
            format!("{}{query}", request.url().path()),
            format!("/repos/sample-owner/sample-notes{}", expected.path)
        );
        let body = request
            .body()
            .and_then(psc_transport::Body::as_bytes)
            .map(serde_json::from_slice::<serde_json::Value>)
            .transpose()
            .map_err(|_| RepositoryError::Incomplete)?;
        assert_eq!(body, expected.body);
        Ok((expected.status, expected.response.to_string().into_bytes()))
    }
}

fn observed() -> Snapshot {
    Snapshot {
        repository_id: 1700,
        branch: "devices/sample".into(),
        commit: HEAD.into(),
        tree: ROOT.into(),
        files: BTreeMap::from([(
            "old.md".into(),
            BlobEntry {
                sha: BLOB.into(),
                mode: "100644".into(),
            },
        )]),
        unavailable: BTreeSet::new(),
    }
}

fn ref_body(sha: &str) -> serde_json::Value {
    json!({"ref":"refs/heads/devices/sample","object":{"sha":sha}})
}

fn repo_info() -> Exchange {
    Exchange {
        method: Method::GET,
        path: String::new(),
        body: None,
        status: StatusCode::OK,
        response: json!({"id":1700,"private":true,"permissions":{"push":true}}),
    }
}

fn ref_read(sha: &str) -> Exchange {
    Exchange {
        method: Method::GET,
        path: "/git/ref/heads/devices/sample".into(),
        body: None,
        status: StatusCode::OK,
        response: ref_body(sha),
    }
}

fn candidate() -> [Exchange; 6] {
    let uploaded = adapter::blob_id(b"note");
    [
        repo_info(),
        ref_read(HEAD),
        Exchange {
            method: Method::POST,
            path: "/git/blobs".into(),
            body: Some(json!({"content":"bm90ZQ==","encoding":"base64"})),
            status: StatusCode::CREATED,
            response: json!({"sha":uploaded}),
        },
        Exchange {
            method: Method::POST,
            path: "/git/trees".into(),
            body: Some(json!({"base_tree":ROOT,"tree":[
                {"path":"new.md","mode":"100644","type":"blob","sha":uploaded},
                {"path":"old.md","mode":"100644","type":"blob","sha":null}
            ]})),
            status: StatusCode::CREATED,
            response: json!({"sha":SUBTREE}),
        },
        Exchange {
            method: Method::POST,
            path: "/git/commits".into(),
            body: Some(json!({"tree":SUBTREE,"parents":[HEAD],"message":"Synthetic cycle"})),
            status: StatusCode::CREATED,
            response: json!({"sha":PREVIOUS}),
        },
        ref_read(HEAD),
    ]
}

#[tokio::test]
async fn publishes_one_non_force_commit_or_preserves_a_concurrent_winner()
-> Result<(), RepositoryError> {
    let repo = selected()?;
    let changes = [
        Change::Put {
            path: "new.md",
            expected: None,
            bytes: b"note",
        },
        Change::Remove {
            path: "old.md",
            expected: BLOB,
        },
    ];
    for status in [StatusCode::OK, StatusCode::UNPROCESSABLE_ENTITY] {
        let mut plan: VecDeque<_> = candidate().into();
        plan.push_back(Exchange {
            method: Method::PATCH,
            path: "/git/refs/heads/devices/sample".into(),
            body: Some(json!({"sha":PREVIOUS,"force":false})),
            status,
            response: ref_body(PREVIOUS),
        });
        if status != StatusCode::OK {
            plan.push_back(ref_read(ROOT));
        }
        let transport = Batch(Mutex::new(plan));
        let result = repo
            .publish(&transport, &observed(), &changes, "Synthetic cycle")
            .await;
        if status == StatusCode::OK {
            assert_eq!(result?, PREVIOUS);
        } else {
            assert_eq!(result, Err(RepositoryError::StaleObservation));
        }
        assert!(
            transport
                .0
                .lock()
                .map_err(|_| RepositoryError::Incomplete)?
                .is_empty()
        );
    }
    Ok(())
}

#[tokio::test]
async fn stale_branch_and_stale_file_guards_stop_before_any_write() -> Result<(), RepositoryError> {
    let repo = selected()?;
    let transport = Batch(Mutex::new([repo_info(), ref_read(ROOT)].into()));
    let changes = [Change::Remove {
        path: "old.md",
        expected: BLOB,
    }];
    assert_eq!(
        repo.publish(&transport, &observed(), &changes, "Synthetic cycle")
            .await,
        Err(RepositoryError::StaleObservation),
    );
    assert!(
        transport
            .0
            .lock()
            .map_err(|_| RepositoryError::Incomplete)?
            .is_empty()
    );
    let changes = [Change::Remove {
        path: "old.md",
        expected: ROOT,
    }];
    assert_eq!(
        repo.publish(&transport, &observed(), &changes, "Synthetic cycle")
            .await,
        Err(RepositoryError::StaleObservation),
    );
    Ok(())
}

#[tokio::test]
async fn initializes_only_an_empty_repository_and_verifies_the_chosen_branch()
-> Result<(), RepositoryError> {
    let repo = selected()?;
    for empty in [false, true] {
        let mut plan = VecDeque::from([
            repo_info(),
            Exchange {
                method: Method::GET,
                path: "/commits?per_page=1".into(),
                body: None,
                status: if empty {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::OK
                },
                response: json!({}),
            },
        ]);
        if empty {
            plan.extend([
                Exchange {
                    method: Method::PUT, path: "/contents/PSC/workspace.json".into(),
                    body: Some(json!({"message":"Synthetic init","branch":"devices/sample","content":"e30="})),
                    status: StatusCode::CREATED, response: json!({"commit":{"sha":HEAD,"parents":[]}}),
                },
                repo_info(),
                ref_read(HEAD),
            ]);
        }
        let transport = Batch(Mutex::new(plan));
        let result = repo
            .bootstrap(&transport, "PSC/workspace.json", b"{}", "Synthetic init")
            .await;
        if empty {
            assert_eq!(result?, HEAD);
        } else {
            assert_eq!(result, Err(RepositoryError::StaleObservation));
        }
        assert!(
            transport
                .0
                .lock()
                .map_err(|_| RepositoryError::Incomplete)?
                .is_empty()
        );
    }
    Ok(())
}

#[test]
fn distinguishes_github_rate_limits_from_access_denied() {
    let now = UNIX_EPOCH + std::time::Duration::from_millis(1_000_500);
    let mut headers = HeaderMap::new();
    let forbidden = StatusCode::FORBIDDEN;
    let limited = |seconds| {
        Some(RepositoryError::RateLimited {
            retry_after_seconds: Some(seconds),
        })
    };

    assert_eq!(
        rate_limit(
            forbidden,
            &headers,
            br#"{"message":"Resource not accessible"}"#,
            now
        ),
        None
    );
    assert_eq!(
        rate_limit(
            forbidden,
            &headers,
            br#"{"message":"You have exceeded a secondary rate limit."}"#,
            now
        ),
        limited(60)
    );
    assert_eq!(
        rate_limit(StatusCode::TOO_MANY_REQUESTS, &headers, &[], now),
        limited(60)
    );

    headers.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
    headers.insert("x-ratelimit-reset", HeaderValue::from_static("1040"));
    assert_eq!(rate_limit(forbidden, &headers, &[], now), limited(40));
    headers.insert(header::RETRY_AFTER, HeaderValue::from_static("55"));
    assert_eq!(rate_limit(forbidden, &headers, &[], now), limited(55));
    assert_eq!(
        rate_limit(StatusCode::TOO_MANY_REQUESTS, &headers, &[], now),
        limited(55)
    );
    headers.insert(
        header::RETRY_AFTER,
        HeaderValue::from_static("Thu, 01 Jan 1970 00:17:10 GMT"),
    );
    assert_eq!(rate_limit(forbidden, &headers, &[], now), limited(30));
    assert_eq!(
        rate_limit(StatusCode::UNAUTHORIZED, &headers, &[], now),
        None
    );
}

fn inline_plan(listed_note_sha: &str) -> VecDeque<Exchange> {
    let binary = blob_id(&[0xff, 0xfe]);
    let note = blob_id(b"note");
    [
        repo_info(),
        ref_read(HEAD),
        Exchange {
            method: Method::POST,
            path: "/git/blobs".into(),
            body: Some(json!({"content":"//4=","encoding":"base64"})),
            status: StatusCode::CREATED,
            response: json!({"sha":binary}),
        },
        Exchange {
            method: Method::POST,
            path: "/git/trees".into(),
            body: Some(json!({"base_tree":ROOT,"tree":[
                {"path":"bin.dat","mode":"100644","type":"blob","sha":binary},
                {"path":"new.md","mode":"100644","type":"blob","content":"note"},
                {"path":"old.md","mode":"100644","type":"blob","sha":null}
            ]})),
            status: StatusCode::CREATED,
            response: json!({"sha":SUBTREE}),
        },
        Exchange {
            method: Method::GET,
            path: format!("/git/trees/{SUBTREE}?recursive=1"),
            body: None,
            status: StatusCode::OK,
            response: json!({"sha":SUBTREE,"truncated":false,"tree":[
                {"path":"bin.dat","mode":"100644","type":"blob","sha":binary},
                {"path":"new.md","mode":"100644","type":"blob","sha":listed_note_sha}
            ]}),
        },
    ]
    .into_iter()
    .chain((listed_note_sha == note).then(|| Exchange {
        method: Method::POST,
        path: "/git/commits".into(),
        body: Some(json!({"tree":SUBTREE,"parents":[HEAD],"message":"Synthetic cycle"})),
        status: StatusCode::CREATED,
        response: json!({"sha":PREVIOUS}),
    }))
    .chain((listed_note_sha == note).then(|| ref_read(HEAD)))
    .chain((listed_note_sha == note).then(|| Exchange {
        method: Method::PATCH,
        path: "/git/refs/heads/devices/sample".into(),
        body: Some(json!({"sha":PREVIOUS,"force":false})),
        status: StatusCode::OK,
        response: ref_body(PREVIOUS),
    }))
    .collect()
}

fn inline_changes() -> [Change<'static>; 3] {
    [
        Change::Put {
            path: "new.md",
            expected: None,
            bytes: b"note",
        },
        Change::Put {
            path: "bin.dat",
            expected: None,
            bytes: &[0xff, 0xfe],
        },
        Change::Remove {
            path: "old.md",
            expected: BLOB,
        },
    ]
}

#[tokio::test]
async fn small_text_travels_in_the_tree_request_and_other_bytes_keep_their_blob()
-> Result<(), RepositoryError> {
    let transport = Batch(Mutex::new(inline_plan(&blob_id(b"note"))));
    let result = selected_with(10, 500_000)?
        .publish(
            &transport,
            &observed(),
            &inline_changes(),
            "Synthetic cycle",
        )
        .await;
    assert_eq!(result?, PREVIOUS);
    assert!(
        transport
            .0
            .lock()
            .map_err(|_| RepositoryError::Incomplete)?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn a_new_tree_that_does_not_hold_the_inline_text_is_never_committed()
-> Result<(), RepositoryError> {
    let transport = Batch(Mutex::new(inline_plan(BLOB)));
    let result = selected_with(10, 500_000)?
        .publish(
            &transport,
            &observed(),
            &inline_changes(),
            "Synthetic cycle",
        )
        .await;
    assert_eq!(result, Err(RepositoryError::Incomplete));
    assert!(
        transport
            .0
            .lock()
            .map_err(|_| RepositoryError::Incomplete)?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn text_beyond_the_inline_budget_uses_a_blob_request() -> Result<(), RepositoryError> {
    let mut plan: VecDeque<_> = candidate().into();
    plan.push_back(Exchange {
        method: Method::PATCH,
        path: "/git/refs/heads/devices/sample".into(),
        body: Some(json!({"sha":PREVIOUS,"force":false})),
        status: StatusCode::OK,
        response: ref_body(PREVIOUS),
    });
    let transport = Batch(Mutex::new(plan));
    let changes = [
        Change::Put {
            path: "new.md",
            expected: None,
            bytes: b"note",
        },
        Change::Remove {
            path: "old.md",
            expected: BLOB,
        },
    ];
    let result = selected_with(10, 3)?
        .publish(&transport, &observed(), &changes, "Synthetic cycle")
        .await;
    assert_eq!(result?, PREVIOUS);
    Ok(())
}
