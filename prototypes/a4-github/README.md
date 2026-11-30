# A4: GitHub sync feasibility

This disposable Phase A probe uses PowerShell 7 and the GitHub REST API. It is kept separate from production code. Use a dedicated empty private test repository and a test GitHub App with Device Flow enabled and Contents read/write permission limited to that repository.

Run from this directory in PowerShell 7:

```powershell
$clientId = Read-Host 'Test GitHub App Client ID'
$testRepository = Read-Host 'Dedicated private repository (owner/name)'
./probe.ps1 -ClientId $clientId -TestRepository $testRepository
```

Approve the device code in the test account. The script keeps the resulting token in memory and prints the check results. It verifies the authenticated user, exact private repository, push permission, and empty history before writing. It leaves the synthetic commits and experiment branch in the test repository. If non-default initialization is rejected, the fallback creates one seed commit on the test repository's default branch and then creates the experiment branch. A full rerun needs a fresh empty test repository. Add `-UploadsOnly` to reuse the same private test repository for the size checks after the experiment branch exists.

For the size follow-up, run with `-UploadsOnly` from a different authorized workstation or runner. A small Base64 blob must be created before the 10 MB request. The 30 MB and 60 MB requests are sent only after the 10 MB request returns HTTP 201 with a blob SHA. Record the HTTP status for each attempted size and whether a blob SHA was returned.

The probe measures bootstrap, a two-file single commit, stale branch-tip rejection with force disabled, ordinary versus no-cache reads after a write, commit comparison against 301 changed paths, and raw Git Blob API submissions at 10, 30 and 60 decimal MB. The bulk compare case and the size checks create Git objects without adding those objects to the experiment branch's history.

## Live results

The first run used the dedicated private test repository on 2026-11-29.

- The test GitHub App completed device sign-in and could write to the empty private repository.
- Creating initial content directly on the chosen non-default branch returned HTTP 201. Reading that branch returned HTTP 200 and the expected first commit. The fallback was unnecessary for this run.
- Two changed files were published in one commit. A competing commit based on the old tip was rejected with HTTP 422 when force was disabled. Re-reading the branch verified that the winning commit remained in place.
- The first ordinary read and the first read with `Cache-Control: no-cache` both saw the new tip. A single run cannot establish whether intermittent stale reads require the header.
- The compare endpoint returned 300 of 301 changed paths, while a recursive Git tree read returned all 301 and reported no truncation. Treat a result at the compare limit as potentially incomplete and reconcile using a complete tree or another verified path.
- Both 10 MB Base64 blob submissions returned HTTP 401. In the fresh sign-in retry, a small UTF-8 upload returned HTTP 201 first, and a repository read still returned HTTP 200 afterward. All three retry responses carried a GitHub request ID. The probe stopped before sending 30 or 60 MB. The cause of the Windows HTTP 401 responses remains unknown.

### Mac upload follow-up, 2026-11-30

The owner ran the upload-only probe from PR #13 (`4042ce4`) on a Mac and supplied the Terminal output. Sizes are decimal MB.

| Payload | HTTP | Blob SHA returned |
| --- | --- | --- |
| Small Base64 control | 201 | Yes |
| 10 MB | 201 | Yes |
| 30 MB | 201 | Yes |
| 60 MB | 422 | No |

For A6, recommend 30,000,000 bytes as the conservative GitHub upload cap for v1. It is the largest successful test. The 60 MB request was rejected. The output did not include the error body, and intermediate sizes were not tested, leaving the precise cause and ceiling unknown. These calls tested blob creation without adding the size-test blobs to a commit or measuring downloads.

## Sources

Official GitHub documentation, checked 2026-11-29: [device flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app), [Git database initialization](https://docs.github.com/en/rest/guides/using-the-rest-api-to-interact-with-your-git-database), [references](https://docs.github.com/en/rest/git/refs), [commit comparisons](https://docs.github.com/en/rest/commits/commits#compare-two-commits), [blobs](https://docs.github.com/en/rest/git/blobs).
