using CUE4Parse.Compression;
using CUE4Parse.FileProvider;
using CUE4Parse.FileProvider.Objects;
using CUE4Parse.MappingsProvider.Usmap;
using CUE4Parse.UE4.Assets.Exports.SkeletalMesh;
using CUE4Parse.UE4.IO.Objects;
using CUE4Parse.UE4.Versions;
using CUE4Parse_Conversion;
using CUE4Parse_Conversion.Options;
using Serilog;

try
{
    if (args.Length < 5)
        throw new ArgumentException("Expected game End directory, mapping, Oodle DLL, export directory and one or more skeletal mesh paths.");

    Log.Logger = new LoggerConfiguration().MinimumLevel.Error().WriteTo.Console().CreateLogger();
    var game = new DirectoryInfo(args[0]);
    var paks = new DirectoryInfo(Path.Combine(game.FullName, "Content", "Paks"));
    var mods = new DirectoryInfo(Path.Combine(game.FullName, "Mods"));
    OodleHelper.Initialize(Path.GetFullPath(args[2]));

    using var provider = new DefaultFileProvider(paks, SearchOption.TopDirectoryOnly,
        new VersionContainer(EGame.GAME_FinalFantasy7Rebirth), StringComparer.OrdinalIgnoreCase);
    provider.MappingsContainer = new FileUsmapTypeMappingsProvider(args[1]);
    provider.Initialize();
    foreach (var directory in new[] { new DirectoryInfo(Path.Combine(paks.FullName, "~mods")), mods })
    {
        if (!directory.Exists)
            continue;
        foreach (var archive in directory.EnumerateFiles("*", SearchOption.AllDirectories)
                     .Where(file => file.Extension is ".pak" or ".utoc")
                     .OrderBy(file => file.FullName, StringComparer.OrdinalIgnoreCase))
        {
            provider.RegisterVfs(archive);
        }
    }
    provider.Mount();

    for (int index = 4; index < args.Length; index++)
    {
        string requested = args[index];
        int dot = requested.LastIndexOf('.');
        if (dot <= 1 || !requested.StartsWith('/') || dot == requested.Length - 1)
            throw new ArgumentException($"Invalid mesh object path: {requested}");

        string package = requested[..dot];
        string name = requested[(dot + 1)..];
        var mesh = ResolveMesh(provider, paks, package, name);

        string output = Path.Combine(args[3], (index - 4).ToString());
        var session = new ExportSession();
        session.Add(mesh);
        var results = await session.RunAsync(output, new ExportOptions(meshFormat: EMeshFormat.Gltf2));
        var exported = results
            .Where(result => result.Success)
            .SelectMany(result => result.DiskFilePaths ?? [])
            .Any(path => path.EndsWith(".glb", StringComparison.OrdinalIgnoreCase));
        if (!exported)
        {
            var error = results.FirstOrDefault(result => result.Error is not null)?.Error;
            throw new InvalidOperationException($"Could not export {requested} to glTF.", error);
        }
    }
    return 0;
}
catch (Exception error)
{
    Console.Error.WriteLine(error.InnerException is null
        ? error.Message
        : $"{error.Message} {error.GetBaseException().Message}");
    return 1;
}

static USkeletalMesh ResolveMesh(DefaultFileProvider provider, DirectoryInfo paks, string package, string name)
{
    int partition = package.IndexOf('/', 1);
    string path = package.StartsWith("/Game/", StringComparison.OrdinalIgnoreCase)
        ? $"End/Content/{package[6..]}.uasset"
        : partition > 1
            ? $"End/Mods/{package[1..partition]}/Content/{package[(partition + 1)..]}.uasset"
            : "";

    if (package.StartsWith("/Game/", StringComparison.OrdinalIgnoreCase) &&
        provider.Files.TryGetValues(path, out var entries))
    {
        // A replacement in ~mods can use the exact stock path. Prefer the
        // official mesh when Rebirth identifies the preview as a stock asset.
        var official = entries.OfType<FIoStoreEntry>().FirstOrDefault(entry =>
            string.Equals(Path.GetDirectoryName(entry.Vfs.Path), paks.FullName,
                StringComparison.OrdinalIgnoreCase));
        if (official is not null)
        {
            return LoadMesh(provider, official, name);
        }
    }
    if (provider.FilesById.TryGetValue(FPackageId.FromName(package), out var byId))
    {
        return LoadMesh(provider, byId, name);
    }
    if (provider.Files.TryGetValue(path, out var file))
    {
        return LoadMesh(provider, file, name);
    }
    throw new FileNotFoundException($"Could not find {package} in the installed Rebirth archives.");
}

static USkeletalMesh LoadMesh(DefaultFileProvider provider, GameFile file, string name)
{
    return provider.LoadPackage(file).GetExports().OfType<USkeletalMesh>()
        .SingleOrDefault(mesh => mesh.Name.Equals(name, StringComparison.OrdinalIgnoreCase)
                                 && mesh.LODModels is { Length: > 0 })
        ?? throw new InvalidDataException($"Could not decode skeletal mesh {name} from {file.Path}.");
}
