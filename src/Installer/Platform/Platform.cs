using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using BigWalkVRInstaller.Services;

namespace BigWalkVRInstaller
{
    public static partial class Platform
    {
        public static string FindSteamGame(string folderName, string exeName) => SteamLibraries()
            .Select(library => Path.Combine(library, "steamapps", "common", folderName))
            .Where(candidate => InstallerFileSystem.HasFile(candidate, exeName))
            .Select(InstallerFileSystem.Canonical)
            .FirstOrDefault();

        static IEnumerable<string> SteamLibraries()
        {
            var steam = SteamRoot();
            if (steam == null) yield break;
            yield return steam;

            var vdf = Path.Combine(steam, "steamapps", "libraryfolders.vdf");
            if (!File.Exists(vdf)) yield break;

            string text;
            try { text = File.ReadAllText(vdf); }
            catch { yield break; }

            foreach (Match match in Regex.Matches(text, "\"path\"\\s+\"(.+?)\""))
            {
                var path = match.Groups[1].Value.Replace(@"\\", @"\");
                if (Directory.Exists(path)) yield return path;
            }
        }
    }
}
