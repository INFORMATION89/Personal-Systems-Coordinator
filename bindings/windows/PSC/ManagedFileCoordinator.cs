using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace PSC;

/// <summary>
/// Coordinates explicitly registered app-private directories within one process.
/// Registering a directory is a host guarantee that all of its writers use
/// <see cref="WithAccess"/>. It does not hold back other processes, a second instance of the
/// app, editors or cloud-drive clients.
/// </summary>
public sealed class ManagedFileCoordinator : FileCoordinator
{
    private static readonly object Gate = new();
    private static readonly Dictionary<string, string[]> Leases = new();

    private readonly HashSet<string> managed;
    private readonly Func<string, bool>? removeFiles;
    private readonly HashSet<string> owned = new();

    /// <param name="managedDirectories">Existing directories the app controls.</param>
    /// <param name="removeFiles">
    /// Optional cleanup of the app's own files in a directory, used when the user disconnects
    /// and asks for local files to be removed.
    /// </param>
    public ManagedFileCoordinator(
        IEnumerable<string> managedDirectories, Func<string, bool>? removeFiles = null)
    {
        managed = managedDirectories.Select(Normalize).ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (!managed.All(Directory.Exists))
        {
            throw new ArgumentException("Managed directories must exist.", nameof(managedDirectories));
        }
        this.removeFiles = removeFiles;
    }

    public string? Acquire(string[] directories)
    {
        var requested = directories.Select(Normalize).ToArray();
        if (requested.Length == 0 || !requested.All(path => managed.Contains(path) && Directory.Exists(path)))
        {
            return null;
        }
        lock (Gate)
        {
            if (requested.Any(path => Leases.Values.Any(held => held.Any(other => Overlaps(path, other)))))
            {
                return null;
            }
            var lease = Guid.NewGuid().ToString("N");
            Leases[lease] = requested;
            owned.Add(lease);
            return lease;
        }
    }

    public void Release(string lease)
    {
        lock (Gate)
        {
            if (owned.Remove(lease))
            {
                Leases.Remove(lease);
            }
        }
    }

    public bool RemoveAppFiles(string lease, string directory)
    {
        var path = Normalize(directory);
        lock (Gate)
        {
            if (!owned.Contains(lease)
                || !Leases[lease].Contains(path, StringComparer.OrdinalIgnoreCase))
            {
                return false;
            }
        }
        return removeFiles?.Invoke(path) == true;
    }

    /// <summary>Run an app-owned write under the same lease PSC uses.</summary>
    /// <exception cref="InvalidOperationException">The lease is held or not managed.</exception>
    public T WithAccess<T>(IEnumerable<string> directories, Func<T> action)
    {
        var lease = Acquire(directories.ToArray())
            ?? throw new InvalidOperationException("A coordinated file lease is unavailable.");
        try
        {
            return action();
        }
        finally
        {
            Release(lease);
        }
    }

    /// <summary>PSC passes resolved paths, which Windows may write with a long-path prefix.</summary>
    private static string Normalize(string path)
    {
        const string uncPrefix = @"\\?\UNC\";
        const string longPrefix = @"\\?\";
        if (path.StartsWith(uncPrefix, StringComparison.OrdinalIgnoreCase))
        {
            path = @"\\" + path[uncPrefix.Length..];
        }
        else if (path.StartsWith(longPrefix, StringComparison.Ordinal))
        {
            path = path[longPrefix.Length..];
        }
        return Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
    }

    private static bool Overlaps(string a, string b) => Contains(a, b) || Contains(b, a);

    private static bool Contains(string parent, string child) =>
        string.Equals(parent, child, StringComparison.OrdinalIgnoreCase)
        || child.StartsWith(
            Path.EndsInDirectorySeparator(parent) ? parent : parent + Path.DirectorySeparatorChar,
            StringComparison.OrdinalIgnoreCase);
}
