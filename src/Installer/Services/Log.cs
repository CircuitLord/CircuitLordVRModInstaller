using System;
using System.IO;

namespace BigWalkVRInstaller.Services
{
    // persistent installer log, ~/.local/share on linux and LocalAppData on windows
    public static class Log
    {
        const long MaxBytes = 2 * 1024 * 1024;
        static readonly object Lock = new object();

        public static readonly string FilePath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "CircuitLordVRModInstaller", "installer.log");
        public static readonly string OldFilePath = Path.ChangeExtension(FilePath, ".old.log");

        public static void Write(string message)
        {
            lock (Lock)
            {
                Directory.CreateDirectory(Path.GetDirectoryName(FilePath));
                // keeps the previous log beside the current one
                var file = new FileInfo(FilePath);
                if (file.Exists && file.Length > MaxBytes)
                {
                    File.Delete(OldFilePath);
                    File.Move(FilePath, OldFilePath);
                }
                File.AppendAllText(FilePath, DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss.fff") + " " + message + Environment.NewLine);
            }
        }

        public static void Error(string context, Exception error) => Write(context + ": " + error);
    }
}
