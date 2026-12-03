using System;
using System.Diagnostics;
using System.IO;
using System.Linq;

namespace BigWalkVRInstaller
{
    public static partial class Platform
    {
        public static ReleaseInfo InstallerRelease(Manifest manifest) => manifest.installerLinux;

        // the frame never had the portable installer
        public static bool UpgradedFromPortable() => false;

        // the running bundle reads from its file, so a shell swaps it after exit and restarts with the same arguments
        public static void ApplyUpdate(byte[] binary)
        {
            var exe = Environment.ProcessPath;
            var download = exe + ".new";
            File.WriteAllBytes(download, binary);
            File.SetUnixFileMode(download, File.GetUnixFileMode(exe) | UnixFileMode.UserExecute);
            var script = "pid=$1 exe=$2; shift 2; while kill -0 \"$pid\" 2> /dev/null; do sleep 0.2; done; mv -f \"$exe.new\" \"$exe\"; exec \"$exe\" \"$@\"";
            Process.Start("/bin/sh", new[] { "-c", script, "sh", Environment.ProcessId.ToString(), exe }.Concat(Environment.GetCommandLineArgs().Skip(1)));
        }

        public static bool RunUninstall(string[] args) => false;
    }
}
