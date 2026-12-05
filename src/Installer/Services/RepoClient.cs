using System;
using System.ComponentModel;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Tasks;

namespace BigWalkVRInstaller.Services
{
    public static class RepoClient
    {
        static readonly HttpClient Http;
        // unpublished builds for local testing, packages in it may be file URLs
        public static readonly string LocalManifest = Environment.GetEnvironmentVariable("CIRCUITLORD_LOCAL_MANIFEST");

        static RepoClient()
        {
#if NETFRAMEWORK
            // .NET Framework leaves TLS 1.2 to the OS default, which older Windows lacks
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
#endif
            Http = new HttpClient { Timeout = TimeSpan.FromMinutes(10) };
            Http.DefaultRequestHeaders.UserAgent.ParseAdd("CircuitLordVRModInstaller");
        }

        public static async Task<Manifest> FetchManifest(string url)
        {
            string json;
            if (LocalManifest != null) json = File.ReadAllText(LocalManifest);
            else
            {
                RequireHttps(url);
                // cache buster, raw.githubusercontent holds manifests for a few minutes
                var bust = url + (url.Contains("?") ? "&" : "?") + "t=" + DateTimeOffset.UtcNow.ToUnixTimeSeconds();
                json = await Http.GetStringAsync(bust);
            }
            var manifest = JsonUtil.Deserialize<Manifest>(json);
            if (manifest?.schemaVersion != 4 || manifest.bepinex == null || manifest.mods == null || manifest.titanfall2addons == null) throw new Exception("invalid manifest schema");
            return manifest;
        }

        public static string DescribeError(Exception error)
        {
            var details = new StringBuilder();
            for (var cause = error; cause != null; cause = cause.InnerException)
            {
                if (details.Length > 0) details.AppendLine();
                details.Append($"{cause.GetType().Name} (0x{cause.HResult:X8}): {cause.Message}");
                if (cause is WebException web) details.Append($" [network: {web.Status}]");
                if (cause is Win32Exception windows) details.Append($" [Windows error: {windows.NativeErrorCode}]");
            }
            return details.ToString();
        }

        public static async Task<byte[]> Download(string url, string expectedSha256, IProgress<double> progress = null)
        {
            ValidateSha256(expectedSha256);
            Log.Write("download " + url);

            byte[] bytes;
            if (LocalManifest != null && new Uri(url).IsFile)
            {
                using (var stream = File.OpenRead(new Uri(url).LocalPath))
                    bytes = await Read(stream, stream.Length, progress);
            }
            else
            {
                RequireHttps(url);
                using (var response = await Http.GetAsync(url, HttpCompletionOption.ResponseHeadersRead))
                {
                    response.EnsureSuccessStatusCode();
                    using (var stream = await response.Content.ReadAsStreamAsync())
                        bytes = await Read(stream, response.Content.Headers.ContentLength ?? 0, progress);
                }
            }

            var actual = Sha256(bytes);
            Log.Write($"downloaded {bytes.Length} bytes, sha256 {actual}");
            if (!string.Equals(actual, expectedSha256, StringComparison.OrdinalIgnoreCase))
                throw new Exception($"sha256 mismatch for {url}");
            return bytes;
        }

        // keeps only the latest package in the directory, so updates skip an unchanged download
        public static async Task<byte[]> CachedDownload(string url, string expectedSha256, string directory, IProgress<double> progress = null)
        {
            var path = Path.Combine(directory, expectedSha256.ToLowerInvariant() + ".zip");
            if (File.Exists(path))
            {
                var cached = await Task.Run(() => File.ReadAllBytes(path));
                if (string.Equals(Sha256(cached), expectedSha256, StringComparison.OrdinalIgnoreCase))
                {
                    Log.Write("using verified cache " + path);
                    progress?.Report(1);
                    return cached;
                }
            }
            var bytes = await Download(url, expectedSha256, progress);
            Directory.CreateDirectory(directory);
            foreach (var old in Directory.GetFiles(directory)) File.Delete(old);
            File.WriteAllBytes(path, bytes);
            return bytes;
        }

        static async Task<byte[]> Read(Stream stream, long total, IProgress<double> progress)
        {
            using (var buffer = new MemoryStream())
            {
                var chunk = new byte[81920];
                int read;
                while ((read = await stream.ReadAsync(chunk, 0, chunk.Length)) > 0)
                {
                    buffer.Write(chunk, 0, read);
                    if (total > 0) progress?.Report((double)buffer.Length / total);
                }
                return buffer.ToArray();
            }
        }

        static void RequireHttps(string url)
        {
            if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || !string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase))
                throw new Exception($"URL must use HTTPS: {url}");
        }

        static void ValidateSha256(string value)
        {
            if (value == null || value.Length != 64) throw new Exception("download requires a SHA-256 hash");
            foreach (var c in value)
                if (!Uri.IsHexDigit(c)) throw new Exception("download requires a valid SHA-256 hash");
        }

        public static string Sha256(byte[] bytes)
        {
            using (var sha = SHA256.Create())
                return BitConverter.ToString(sha.ComputeHash(bytes)).Replace("-", "").ToLowerInvariant();
        }
    }
}
