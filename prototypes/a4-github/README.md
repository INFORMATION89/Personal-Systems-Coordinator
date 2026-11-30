# A4: GitHub sync feasibility

This disposable Phase A probe uses PowerShell 7 and the GitHub REST API. It is kept separate from production code. Use a dedicated empty private test repository and a test GitHub App with Device Flow enabled and Contents read/write permission limited to that repository.

Run from this directory in PowerShell 7:

```powershell
$clientId = Read-Host 'Test GitHub App Client ID'
$testRepository = Read-Host 'Dedicated private repository (owner/name)'
./probe.ps1 -ClientId $clientId -TestRepository $testRepository
```

Approve the device code in the test account. The script keeps the resulting token in memory and prints the check results. It verifies the authenticated user, exact private repository, push permission, and empty history before writing. It leaves the synthetic commits and experiment branch in the test repository. If non-default initialization is rejected, the fallback creates one seed commit on the test repository's default branch and then creates the experiment branch. A full rerun needs a fresh empty test repository. Add `-UploadsOnly` to reuse the same private test repository for the size checks after the experiment branch exists.

The probe measures bootstrap, a two-file single commit, stale branch-tip rejection with force disabled, ordinary versus no-cache reads after a write, commit comparison against 301 changed paths, and raw Git Blob API submissions at 10, 30 and 60 decimal MB. The bulk compare case and the size checks create Git objects without adding those objects to the experiment branch's history.

## Live results

The first run used the dedicated private test repository on 2026-11-29.

- The test GitHub App completed device sign-in and could write to the empty private repository.
- Creating initial content directly on the chosen non-default branch returned HTTP 201. Reading that branch returned HTTP 200 and the expected first commit. The fallback was unnecessary for this run.
- Two changed files were published in one commit. A competing commit based on the old tip was rejected with HTTP 422 when force was disabled. Re-reading the branch verified that the winning commit remained in place.
- The first ordinary read and the first read with `Cache-Control: no-cache` both saw the new tip. A single run cannot establish whether intermittent stale reads require the header.
- The compare endpoint returned 300 of 301 changed paths, while a recursive Git tree read returned all 301 and reported no truncation. Treat a result at the compare limit as potentially incomplete and reconcile using a complete tree or another verified path.
- The first 10 MB blob submission returned HTTP 401. The probe stopped before the 30 and 60 MB requests. An access failure provides no evidence of a provider size limit.

## Sources

Official GitHub documentation, checked 2026-11-29: [device flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app), [Git database initialization](https://docs.github.com/en/rest/guides/using-the-rest-api-to-interact-with-your-git-database), [references](https://docs.github.com/en/rest/git/refs), [commit comparisons](https://docs.github.com/en/rest/commits/commits#compare-two-commits), [blobs](https://docs.github.com/en/rest/git/blobs).
