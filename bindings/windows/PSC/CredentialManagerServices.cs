using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Security.Cryptography;
using System.Text.Json;

namespace PSC;

/// <summary>
/// Stores PSC's credentials as generic credentials in Windows Credential Manager, local to this
/// machine. Windows protects them for the signed-in user; other programs running as that user
/// can read them. Secrets pass only through the Credential Manager API.
/// </summary>
public sealed class CredentialManagerServices : PlatformServices
{
    private const uint GenericCredential = 1;
    private const uint PersistOnThisMachine = 2;
    private const int NotFound = 1168;
    // CRED_MAX_CREDENTIAL_BLOB_SIZE in wincred.h.
    private const int MaxBlobBytes = 5 * 512;

    private readonly string service;
    private readonly Func<bool> offline;

    /// <param name="service">A name unique to the app, such as its reverse-domain identifier.</param>
    /// <param name="offline">Optional network hint.</param>
    public CredentialManagerServices(string service, Func<bool>? offline = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(service);
        this.service = service;
        this.offline = offline ?? (static () => false);
    }

    public bool IsOffline() => offline();

    public CredentialLookup LoadGithubCredential(string connection)
    {
        if (!CredRead(Target(connection), GenericCredential, 0, out var handle))
        {
            return Marshal.GetLastPInvokeError() == NotFound
                ? new CredentialLookup.Missing()
                : new CredentialLookup.Unavailable();
        }
        byte[] blob = [];
        try
        {
            var native = Marshal.PtrToStructure<NativeCredential>(handle);
            if (native.CredentialBlobSize is 0 or > MaxBlobBytes)
            {
                return new CredentialLookup.Unavailable();
            }
            blob = new byte[native.CredentialBlobSize];
            Marshal.Copy(native.CredentialBlob, blob, 0, blob.Length);
            var stored = JsonSerializer.Deserialize<Stored>(blob);
            return stored?.AccessToken is null
                ? new CredentialLookup.Unavailable()
                : new CredentialLookup.Available(
                    new GitHubCredential(stored.AccessToken, stored.RefreshToken, stored.ExpiresAt));
        }
        catch (JsonException)
        {
            return new CredentialLookup.Unavailable();
        }
        finally
        {
            CryptographicOperations.ZeroMemory(blob);
            CredFree(handle);
        }
    }

    public bool SaveGithubCredential(string connection, GitHubCredential credential)
    {
        var blob = JsonSerializer.SerializeToUtf8Bytes(
            new Stored(credential.accessToken, credential.refreshToken, credential.expiresAt));
        var memory = IntPtr.Zero;
        try
        {
            if (blob.Length > MaxBlobBytes)
            {
                return false;
            }
            memory = Marshal.AllocHGlobal(blob.Length);
            Marshal.Copy(blob, 0, memory, blob.Length);
            var native = new NativeCredential
            {
                Type = GenericCredential,
                TargetName = Target(connection),
                CredentialBlobSize = (uint)blob.Length,
                CredentialBlob = memory,
                Persist = PersistOnThisMachine,
                UserName = service,
            };
            // CredWrite replaces an existing entry as a whole.
            return CredWrite(ref native, 0);
        }
        finally
        {
            if (memory != IntPtr.Zero)
            {
                Marshal.Copy(new byte[blob.Length], 0, memory, blob.Length);
                Marshal.FreeHGlobal(memory);
            }
            CryptographicOperations.ZeroMemory(blob);
        }
    }

    public bool DeleteGithubCredential(string connection) =>
        CredDelete(Target(connection), GenericCredential, 0)
        || Marshal.GetLastPInvokeError() == NotFound;

    private string Target(string connection) => $"{service}/{connection}";

    private sealed record Stored(string AccessToken, string? RefreshToken, ulong? ExpiresAt);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeCredential
    {
        public uint Flags;
        public uint Type;
        [MarshalAs(UnmanagedType.LPWStr)] public string TargetName;
        [MarshalAs(UnmanagedType.LPWStr)] public string? Comment;
        public FILETIME LastWritten;
        public uint CredentialBlobSize;
        public IntPtr CredentialBlob;
        public uint Persist;
        public uint AttributeCount;
        public IntPtr Attributes;
        [MarshalAs(UnmanagedType.LPWStr)] public string? TargetAlias;
        [MarshalAs(UnmanagedType.LPWStr)] public string? UserName;
    }

    [DllImport("advapi32.dll", EntryPoint = "CredReadW", CharSet = CharSet.Unicode, SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern bool CredRead(string target, uint type, uint flags, out IntPtr credential);

    [DllImport("advapi32.dll", EntryPoint = "CredWriteW", CharSet = CharSet.Unicode, SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern bool CredWrite(ref NativeCredential credential, uint flags);

    [DllImport("advapi32.dll", EntryPoint = "CredDeleteW", CharSet = CharSet.Unicode, SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern bool CredDelete(string target, uint type, uint flags);

    [DllImport("advapi32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern void CredFree(IntPtr buffer);
}
