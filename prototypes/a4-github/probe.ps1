# Disposable Phase A experiment. Run only against a dedicated empty private repository.
param(
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9]+$')][string]$ClientId,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9-]+/[A-Za-z0-9_.-]+$')][string]$TestRepository,
    [switch]$UploadsOnly
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$loginHeaders = @{ Accept = 'application/json' }
$api = "https://api.github.com/repos/$TestRepository"
$branch = 'psc-a4-experiment'
$suffix = [Guid]::NewGuid().ToString('N').Substring(0, 8)

function Invoke-GitHubApi($Method, $Route, $Payload = $null, [switch]$NoCache) {
    $headers = $apiHeaders.Clone()
    if ($NoCache) { $headers['Cache-Control'] = 'no-cache' }
    $request = @{
        Method = $Method; Uri = "$api$Route"; Headers = $headers
        SkipHttpErrorCheck = $true; MaximumRedirection = 0; TimeoutSec = 120
    }
    if ($null -ne $Payload) {
        $request.ContentType = 'application/json'
        $request.Body = ConvertTo-Json -InputObject $Payload -Depth 8 -Compress
    }
    $response = Invoke-WebRequest @request
    $json = $null
    if ($response.Headers['Content-Type'] -like '*json*') { $json = $response.Content | ConvertFrom-Json }
    return @{ Code = [int]$response.StatusCode; Data = $json; GitHubRequestId = [bool]$response.Headers['X-GitHub-Request-Id'] }
}

function Require-Code($Response, $Expected, $Step) {
    if ($Response.Code -ne $Expected) { throw "$Step returned HTTP $($Response.Code), expected $Expected." }
}

function New-ProbeCommit($Parent, $Entries, $Message) {
    $tree = Invoke-GitHubApi POST '/git/trees' @{ base_tree = $Parent.tree.sha; tree = $Entries }
    Require-Code $tree 201 'Create tree'
    $commit = Invoke-GitHubApi POST '/git/commits' @{ message = $Message; tree = $tree.Data.sha; parents = @($Parent.sha) }
    Require-Code $commit 201 'Create commit'
    return $commit.Data
}

function Test-ProbeUploads {
    $controlBytes = [Text.Encoding]::UTF8.GetBytes("Synthetic A4 upload control $suffix")
    $control = Invoke-GitHubApi POST '/git/blobs' @{
        encoding = 'base64'
        content = [Convert]::ToBase64String($controlBytes)
    }
    $controlHasObject = [bool]$control.Data.sha
    Write-Output "Small Base64 Git blob control: HTTP $($control.Code); object returned=$controlHasObject; GitHub request ID present=$($control.GitHubRequestId)."
    Require-Code $control 201 'Small Base64 Git blob control'
    if (-not $controlHasObject) { throw 'Small Base64 control returned no blob SHA.' }
    foreach ($mb in @(10, 30, 60)) {
        $bytes = [byte[]]::new($mb * 1000000)
        [Random]::new(1042).NextBytes($bytes)
        $blob = Invoke-GitHubApi POST '/git/blobs' @{ encoding = 'base64'; content = [Convert]::ToBase64String($bytes) }
        Write-Output "Git Data API blob upload ${mb} MB: HTTP $($blob.Code); object returned=$([bool]$blob.Data.sha); GitHub request ID present=$($blob.GitHubRequestId)."
        $bytes = $null
        if ($blob.Code -in 401, 403) {
            $access = Invoke-GitHubApi GET '' -NoCache
            Write-Output "Repository access after failed upload: HTTP $($access.Code); GitHub request ID present=$($access.GitHubRequestId)."
            throw 'Stopped after access response; upload size remains unverified.'
        }
        if ($blob.Code -eq 429) { throw 'Stopped after a rate-limit response.' }
        if ($mb -eq 10 -and ($blob.Code -ne 201 -or -not $blob.Data.sha)) {
            throw 'Stopped after the 10 MB upload could not be verified.'
        }
    }
}

$device = Invoke-RestMethod 'https://github.com/login/device/code' -Method Post -Headers $loginHeaders -Body @{ client_id = $ClientId } -TimeoutSec 20
if (-not $device.device_code -or $device.verification_uri -ne 'https://github.com/login/device') { throw 'Invalid device sign-in response.' }
Write-Output "GitHub device sign-in code: $($device.user_code)"
$interval = [Math]::Max(5, [int]$device.interval)
$deadline = [DateTimeOffset]::UtcNow.AddSeconds([Math]::Min(600, [int]$device.expires_in))
$auth = $null
while ([DateTimeOffset]::UtcNow -lt $deadline) {
    Start-Sleep -Seconds $interval
    $auth = Invoke-RestMethod 'https://github.com/login/oauth/access_token' -Method Post -Headers $loginHeaders -Body @{
        client_id = $ClientId; device_code = $device.device_code
        grant_type = 'urn:ietf:params:oauth:grant-type:device_code'
    } -TimeoutSec 20
    if ($auth.access_token) { break }
    if ($auth.error -eq 'authorization_pending') { continue }
    if ($auth.error -eq 'slow_down') { $interval = [Math]::Max($interval + 5, [int]$auth.interval); continue }
    throw 'Device sign-in was declined, expired, or rejected.'
}
if (-not $auth.access_token) { throw 'Timed out waiting for device sign-in.' }

$apiHeaders = @{
    Accept = 'application/vnd.github+json'; Authorization = "Bearer $($auth.access_token)"
    'X-GitHub-Api-Version' = '2026-03-10'
}
try {
    $user = Invoke-RestMethod 'https://api.github.com/user' -Headers $apiHeaders -MaximumRedirection 0 -TimeoutSec 20
    if ($user.login -ine $TestRepository.Split('/')[0]) { throw 'Sign in as the dedicated repository owner.' }
    $repo = Invoke-GitHubApi GET ''
    Require-Code $repo 200 'Read repository'
    if ($repo.Data.full_name -ine $TestRepository -or $repo.Data.private -ne $true -or $repo.Data.permissions.push -ne $true) {
        throw 'Expected the exact private test repository with write access.'
    }
    if ($UploadsOnly) {
        Require-Code (Invoke-GitHubApi GET "/git/ref/heads/$branch" -NoCache) 200 'Verify existing experiment branch'
        Test-ProbeUploads
        Write-Output 'A4 upload-only probe finished.'
        return
    }
    $empty = Invoke-GitHubApi GET '/commits?per_page=1' -NoCache
    Require-Code $empty 409 'Confirm empty repository'
    Write-Output 'Verified device flow, write permission, and empty private repository.'

    $refRoute = "/git/ref/heads/$branch"
    $updateRoute = "/git/refs/heads/$branch"
    $initial = @{
        message = 'A4: initialize the disposable test repository'
        content = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("Synthetic PSC A4 probe $suffix"))
        branch = $branch
    }
    $first = Invoke-GitHubApi PUT "/contents/a4-seed-$suffix.md" $initial
    $firstRef = Invoke-GitHubApi GET $refRoute -NoCache
    Write-Output "Non-default bootstrap: contents HTTP $($first.Code), branch read HTTP $($firstRef.Code)."
    if ($first.Code -eq 201) {
        Require-Code $firstRef 200 'Verify initial non-default branch'
        if ($firstRef.Data.object.sha -ne $first.Data.commit.sha) { throw 'Bootstrap branch tip differs from the returned commit.' }
    } elseif ($first.Code -in 404, 409, 422) {
        Require-Code (Invoke-GitHubApi GET '/commits?per_page=1' -NoCache) 409 'Reconfirm empty repository before fallback'
        $initial.Remove('branch')
        $seed = Invoke-GitHubApi PUT "/contents/a4-seed-$suffix.md" $initial
        Require-Code $seed 201 'Initialize the default test branch'
        $created = Invoke-GitHubApi POST '/git/refs' @{ ref = "refs/heads/$branch"; sha = $seed.Data.commit.sha }
        Require-Code $created 201 'Create non-default test branch'
        $firstRef = Invoke-GitHubApi GET $refRoute -NoCache
        Require-Code $firstRef 200 'Verify fallback branch'
        if ($firstRef.Data.object.sha -ne $seed.Data.commit.sha) { throw 'Fallback branch tip differs from the seed commit.' }
        Write-Output 'Fallback succeeded: initialize the default test branch, then create the experiment branch.'
    } else {
        throw "Unexpected bootstrap status HTTP $($first.Code)."
    }

    $plainRead = Invoke-GitHubApi GET $refRoute
    Require-Code $plainRead 200 'Read branch without cache directive'
    $base = Invoke-GitHubApi GET "/git/commits/$($firstRef.Data.object.sha)"
    Require-Code $base 200 'Read initial Git commit'
    $entries = @(
        @{ path = "a4-$suffix/one.md"; mode = '100644'; type = 'blob'; content = 'first synthetic change' }
        @{ path = "a4-$suffix/two.md"; mode = '100644'; type = 'blob'; content = 'second synthetic change' }
    )
    $winner = New-ProbeCommit $base.Data $entries 'A4: write two files in one cycle'
    $loser = New-ProbeCommit $base.Data @(@{ path = "a4-$suffix/stale.md"; mode = '100644'; type = 'blob'; content = 'synthetic stale change' }) 'A4: competing update'
    $advance = Invoke-GitHubApi PATCH $updateRoute @{ sha = $winner.sha; force = $false }
    Require-Code $advance 200 'Advance experiment branch'
    $ordinary = Invoke-GitHubApi GET $refRoute
    $fresh = Invoke-GitHubApi GET $refRoute -NoCache
    Require-Code $ordinary 200 'Read updated branch without cache directive'
    Require-Code $fresh 200 'Read updated branch with no-cache'
    Write-Output "Immediate read after write: ordinary matched=$($ordinary.Data.object.sha -eq $winner.sha); no-cache matched=$($fresh.Data.object.sha -eq $winner.sha)."
    $race = Invoke-GitHubApi PATCH $updateRoute @{ sha = $loser.sha; force = $false }
    $afterRace = Invoke-GitHubApi GET $refRoute -NoCache
    Require-Code $afterRace 200 'Read branch after stale update'
    Write-Output "Stale update HTTP $($race.Code); winning commit preserved=$($afterRace.Data.object.sha -eq $winner.sha)."
    if ($race.Code -notin 409, 422 -or $afterRace.Data.object.sha -ne $winner.sha) { throw 'Stale update safety check failed.' }

    $compare = Invoke-GitHubApi GET "/compare/$($base.Data.sha)...$($winner.sha)" -NoCache
    Require-Code $compare 200 'Compare two-file cycle'
    $changed = @($compare.Data.files | ForEach-Object { $_.filename } | Sort-Object)
    $expected = @($entries | ForEach-Object { $_.path } | Sort-Object)
    if ($compare.Data.ahead_by -ne 1 -or ($changed -join ',') -ne ($expected -join ',')) { throw 'Two-file comparison did not match the expected commit and paths.' }
    Write-Output 'Both changes detected in exactly one commit.'

    $many = @(1..301 | ForEach-Object { @{ path = "a4-$suffix/compare/file-$_.md"; mode = '100644'; type = 'blob'; content = 'synthetic compare boundary' } })
    $manyCommit = New-ProbeCommit $winner $many 'A4: probe changed-file compare limit'
    $capped = Invoke-GitHubApi GET "/compare/$($winner.sha)...$($manyCommit.sha)?per_page=1&page=1" -NoCache
    $manyTree = Invoke-GitHubApi GET "/git/trees/$($manyCommit.tree.sha)?recursive=1" -NoCache
    Require-Code $capped 200 'Compare 301 changed paths'
    Require-Code $manyTree 200 'Read full comparison tree'
    $fullCount = @($manyTree.Data.tree | Where-Object { $_.path -like "a4-$suffix/compare/*" -and $_.type -eq 'blob' }).Count
    Write-Output "Compare showed $(@($capped.Data.files).Count) of $fullCount paths; tree truncated=$($manyTree.Data.truncated)."
    if ($fullCount -ne 301 -or $manyTree.Data.truncated) { throw 'Could not establish the comparison ground truth.' }

    Test-ProbeUploads
    Write-Output "A4 probe finished. Test branch: $branch."
} finally {
    $apiHeaders.Clear()
    $auth = $null
}
