// A standalone check of the Windows package: two devices share a folder workspace.
// Pass --check-credential-store to also round-trip a made-up credential through Windows
// Credential Manager and remove it again.
using System;
using System.IO;
using System.Linq;
using PSC;

var scratch = Directory.CreateTempSubdirectory("psc-sample-").FullName;
try
{
    var workspace = Folder("workspace");
    var first = Device("first", "Windows Sample A");
    var second = Device("second", "Windows Sample B");

    Require(first.Files.Acquire([scratch]) is null, "an unregistered directory was leased");
    first.Files.WithAccess([first.Local], () =>
    {
        Require(first.Files.Acquire([first.Local]) is null, "a held directory was leased twice");
        File.WriteAllText(Path.Combine(first.Local, "sample.md"), "# PSC sample\n");
        return true;
    });

    using var sender = first.Client;
    await sender.BeginConnect(new Route.Folder());
    var created = await sender.OpenOrCreateWorkspace(new ConnectResponse.InitializeFolder(workspace));
    var upload = await sender.SyncNow(null, null);
    Require(upload.error is null && upload.uploaded == 1, $"upload failed: {upload.error}");

    using var receiver = second.Client;
    await receiver.BeginConnect(new Route.Folder());
    var joined = await receiver.CompleteConnect(new ConnectResponse.Folder(workspace));
    Require(joined == created, "the second device joined a different workspace");
    var download = await receiver.SyncNow(null, null);
    Require(download.error is null && download.downloaded == 1, $"download failed: {download.error}");
    Require(
        File.ReadAllText(Path.Combine(second.Local, "sample.md")) == "# PSC sample\n",
        "the downloaded note differs");

    var status = receiver.Status();
    Require(status is { connected: true, route: "folder" } && status.lastSyncAt is not null,
        "status does not describe the finished sync");
    Console.WriteLine($"Folder sync passed. Last sync {status.lastSyncAt}.");

    if (args.Contains("--check-credential-store"))
    {
        CheckCredentialStore();
    }
    return 0;
}
finally
{
    Directory.Delete(scratch, recursive: true);
}

string Folder(params string[] parts) =>
    Directory.CreateDirectory(Path.Combine([scratch, .. parts])).FullName;

(Psc Client, ManagedFileCoordinator Files, string Local) Device(string name, string label)
{
    var local = Folder(name, "content");
    var state = Folder(name, "state");
    var files = new ManagedFileCoordinator([local, state, Folder("workspace")]);
    var config = new Config(
        appId: "psc-sample", appDisplayName: "PSC Sample", appFolderName: "Sample",
        appFormat: 1, appVersion: "0.1.0", deviceLabel: label,
        localFolder: local, dataDir: state, providerClientIds: new(), settings: null);
    return (new Psc(config, null, files), files, local);
}

static void CheckCredentialStore()
{
    var store = new CredentialManagerServices($"psc-sample-selftest-{Guid.NewGuid():N}");
    const string connection = "psc/psc-sample/selftest/github";
    try
    {
        Require(store.LoadGithubCredential(connection) is CredentialLookup.Missing, "not empty");
        foreach (var made in new[]
        {
            new GitHubCredential("made-up-access", "made-up-refresh", 1234),
            new GitHubCredential("made-up-replacement", null, null),
        })
        {
            Require(store.SaveGithubCredential(connection, made), "save was refused");
            Require(
                store.LoadGithubCredential(connection) is CredentialLookup.Available found
                    && found.credential == made,
                "the loaded credential differs");
        }
        var oversized = new GitHubCredential(new string('x', 4096), null, null);
        Require(!store.SaveGithubCredential(connection, oversized), "an oversized entry was accepted");
    }
    finally
    {
        Require(store.DeleteGithubCredential(connection), "delete was refused");
    }
    Require(store.LoadGithubCredential(connection) is CredentialLookup.Missing, "delete left data");
    Require(store.DeleteGithubCredential(connection), "deleting twice was refused");
    Console.WriteLine("Credential Manager round trip passed.");
}

static void Require(bool condition, string failure)
{
    if (!condition)
    {
        throw new InvalidOperationException(failure);
    }
}
