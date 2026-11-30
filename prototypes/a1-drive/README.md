# A1: Google Drive client visibility

This disposable Phase A desktop probe uses Python 3's standard library. It tests whether two Desktop app OAuth clients in one Google Cloud project can access the same synthetic file using only `drive.file`. This isolates the same-account, same-project question before Android packaging or a separate-project comparison.

Use the two JSON files from the PSC Test project. Keep them outside the repository. Enable the Drive API and add a dedicated account under Test users. Run this on a desktop with its own browser:

```sh
python3 probe.py "/path/to/client-a.json" "/path/to/client-b.json"
```

Sign in to both clients with the same dedicated test account. The probe verifies that both sign-ins refer to the same account before writing. It creates one uniquely named folder and one synthetic text file in that account. The folder stays available for inspection. The probe prints a result and HTTP status without printing credentials, tokens, or account identities.

Client A must list and read back its file as a control. Client B is tested by both listing and downloading it. If the result is mixed, or includes unexpected errors, investigate before drawing a design conclusion. This experiment does not test a different Google Cloud project or establish Android support.

Sources checked 2026-11-30: [Google desktop OAuth flow](https://developers.google.com/identity/protocols/oauth2/native-app), [Drive scopes](https://developers.google.com/workspace/drive/api/guides/api-specific-auth), [file creation](https://developers.google.com/workspace/drive/api/guides/create-file), and [file listing](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/list).
