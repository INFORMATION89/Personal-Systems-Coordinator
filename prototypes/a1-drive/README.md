# A1: Google Drive client visibility

This disposable Phase A desktop probe uses Python 3's standard library. It tests whether two Desktop app OAuth clients in one Google Cloud project can access the same synthetic file using only `drive.file`. This isolates the same-account, same-project question before Android packaging or a separate-project comparison.

Use the two JSON files from the PSC Test project. Keep them outside the repository. Enable the Drive API and add a dedicated account under Test users. Run this on a desktop with its own browser:

```sh
python3 probe.py "/path/to/client-a.json" "/path/to/client-b.json"
```

Sign in to both clients with the same dedicated test account. The probe verifies that both sign-ins refer to the same account before writing. It creates one uniquely named folder and one synthetic text file in that account. The folder stays available for inspection. The probe prints a result and HTTP status without printing credentials, tokens, or account identities.

Client A must list and read back its file as a control. Client B is tested by both listing and downloading it. If the result is mixed, or includes unexpected errors, investigate before drawing a design conclusion. The two-client run covers the same project. Add `--client-c` for the cross-project comparison. The probe does not establish Android support.

## Cross-project comparison (E3)

Create one Desktop app OAuth client in a separate test project with the Drive API enabled. Add the same dedicated test account under the new project's External/Testing audience. Keep the three downloaded JSON files outside the repository.

```sh
python3 probe.py "/path/to/client-a.json" "/path/to/client-b.json" --client-c "/path/to/client-c.json"
```

Approve all three sign-ins as the same dedicated user. The run creates one fresh synthetic file. Client B is the same-project control, and Client C attempts to list and download the exact same file from the separate project. An empty listing and HTTP 404 for Client C show isolation in this case when Client B succeeded. Other errors or partial visibility are inconclusive. Save the Client B, Client C, and E3 result lines without paths or account details.

## Live desktop result, 2026-11-30

The owner ran the probe on macOS with two distinct Desktop app clients from one Google Cloud project and the same dedicated Google test account. Both clients requested only `drive.file`.

- Client A listed the synthetic file and read matching content.
- Client B also listed the file. The download returned HTTP 200 and the content matched.
- The same-project desktop probe reported PASS. No file picker or explicit file-sharing step was used.

This establishes same-project access for the two desktop clients tested. Android behavior, additional user accounts, and production support remain unverified.

### Cross-project result, 2026-11-30

The owner ran the three-client desktop probe on macOS with the same dedicated test account and only `drive.file`. Client A created the file and verified it. Client B, from A's project, listed the file and downloaded matching bytes (HTTP 200). Client C, from a separate Cloud project, did not list the file and received HTTP 404 on download. The result supports project isolation for this test, without a picker or explicit sharing.

Sources checked 2026-11-30: [Google desktop OAuth flow](https://developers.google.com/identity/protocols/oauth2/native-app), [Drive scopes](https://developers.google.com/workspace/drive/api/guides/api-specific-auth), [file creation](https://developers.google.com/workspace/drive/api/guides/create-file), and [file listing](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/list).
