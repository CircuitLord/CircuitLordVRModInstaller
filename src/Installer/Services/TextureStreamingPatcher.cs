using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;

namespace BigWalkVRInstaller.Services
{
    public class TextureStreamingRules
    {
        public long bundleSize;
        public string bundleSha256;
        public List<TextureStreamingFile> files = new List<TextureStreamingFile>();
    }

    public class TextureStreamingFile
    {
        public string path;
        public List<long> flags = new List<long>();
    }

    public enum TextureStreamingResult { Patched, AlreadyPatched, NotInstalled, UnsupportedGameVersion, NotEnoughDisk }

    // unpacks data.unity3d to loose player files with m_StreamingMipmaps set so Big Walk VR can stream texture mips
    public static class TextureStreamingPatcher
    {
        const string FileList = "BigWalkVR-texture-streaming.txt";
        const long DiskMargin = 1L << 30;

        static string DataPath(string gamePath) => Path.Combine(gamePath, GameLocator.DataDir);
        static string BundlePath(string gamePath) => Path.Combine(DataPath(gamePath), "data.unity3d");
        static string RulesPath(string gamePath) => Path.Combine(gamePath, "BepInEx", "plugins", "BigWalkVR", "texture-streaming.json");

        public static bool NeedsPatch(string gamePath) => File.Exists(RulesPath(gamePath)) && File.Exists(BundlePath(gamePath));

        public static TextureStreamingResult Apply(string gamePath)
        {
            if (!File.Exists(RulesPath(gamePath))) return TextureStreamingResult.NotInstalled;
            var bundlePath = BundlePath(gamePath);
            if (!File.Exists(bundlePath)) return TextureStreamingResult.AlreadyPatched;

            var rules = JsonUtil.Deserialize<TextureStreamingRules>(File.ReadAllText(RulesPath(gamePath)));
            if (new FileInfo(bundlePath).Length != rules.bundleSize || Sha256(bundlePath) != rules.bundleSha256)
                return TextureStreamingResult.UnsupportedGameVersion;

            var flags = rules.files.ToDictionary(file => file.path, file => file.flags);
            var dataPath = DataPath(gamePath);
            using (var bundle = new FileStream(bundlePath, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 20))
            {
                var archive = UnityFsArchive.Read(bundle);
                long unpackedSize = archive.Nodes.Sum(node => node.Size);
                if (new DriveInfo(Path.GetPathRoot(Path.GetFullPath(dataPath))).AvailableFreeSpace < unpackedSize + DiskMargin)
                    return TextureStreamingResult.NotEnoughDisk;

                // record the files first so uninstall can clean up an interrupted unpack
                File.WriteAllLines(Path.Combine(dataPath, FileList), archive.Nodes.Select(node => node.Path));
                archive.Unpack(bundle, node => Path.Combine(dataPath, node.Path.Replace('/', Path.DirectorySeparatorChar)), node => flags[node.Path]);
            }

            // Unity prefers data.unity3d over loose files, so it goes last
            File.Delete(bundlePath);
            return TextureStreamingResult.Patched;
        }

        // returns true when the game needs a Steam file verification to get data.unity3d back
        public static bool Remove(string gamePath)
        {
            var dataPath = DataPath(gamePath);
            var listPath = Path.Combine(dataPath, FileList);
            if (!File.Exists(listPath)) return false;

            foreach (var relative in File.ReadAllLines(listPath).Where(line => line.Length > 0))
            {
                var path = Path.GetFullPath(Path.Combine(dataPath, relative));
                if (!path.StartsWith(Path.GetFullPath(dataPath) + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                    throw new Exception($"texture streaming file list escapes the game data folder: {relative}");
                if (File.Exists(path)) File.Delete(path);
            }
            File.Delete(listPath);
            return !File.Exists(BundlePath(gamePath));
        }

        static string Sha256(string path)
        {
            using (var sha = SHA256.Create())
            using (var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 20))
                return string.Concat(sha.ComputeHash(stream).Select(b => b.ToString("x2")));
        }
    }

    // reads Unity's UnityFS asset bundle format with uncompressed or LZ4 blocks
    sealed class UnityFsArchive
    {
        public sealed class Node
        {
            public long Offset;
            public long Size;
            public string Path;
        }

        struct Block
        {
            public int UncompressedSize;
            public int CompressedSize;
            public int Flags;
        }

        const int BlockInfoNeedPaddingAtStart = 0x200;
        const int BlocksInfoAtTheEnd = 0x80;

        Block[] _blocks;
        long _dataStart;
        public Node[] Nodes;

        public static UnityFsArchive Read(Stream stream)
        {
            var reader = new BinaryReader(stream);
            if (ReadCString(reader) != "UnityFS") throw new Exception("data.unity3d is not a UnityFS bundle");
            if (ReadInt32(reader) < 7) throw new Exception("unsupported UnityFS version");
            ReadCString(reader);
            ReadCString(reader);
            ReadInt64(reader);
            int compressedInfoSize = ReadInt32(reader);
            int uncompressedInfoSize = ReadInt32(reader);
            int flags = ReadInt32(reader);
            if ((flags & BlocksInfoAtTheEnd) != 0) throw new Exception("unsupported UnityFS block info layout");
            Align(stream, 16);

            var info = Decompress(reader.ReadBytes(compressedInfoSize), uncompressedInfoSize, flags);
            var infoReader = new BinaryReader(new MemoryStream(info));
            infoReader.ReadBytes(16);
            var archive = new UnityFsArchive { _blocks = new Block[ReadInt32(infoReader)] };
            for (int i = 0; i < archive._blocks.Length; i++)
                archive._blocks[i] = new Block { UncompressedSize = ReadInt32(infoReader), CompressedSize = ReadInt32(infoReader), Flags = ReadInt16(infoReader) };
            archive.Nodes = new Node[ReadInt32(infoReader)];
            for (int i = 0; i < archive.Nodes.Length; i++)
            {
                archive.Nodes[i] = new Node { Offset = ReadInt64(infoReader), Size = ReadInt64(infoReader) };
                ReadInt32(infoReader);
                archive.Nodes[i].Path = ReadCString(infoReader);
            }

            if ((flags & BlockInfoNeedPaddingAtStart) != 0) Align(stream, 16);
            archive._dataStart = stream.Position;

            long expected = 0;
            foreach (var node in archive.Nodes)
            {
                if (node.Offset != expected) throw new Exception("UnityFS nodes are not contiguous");
                expected += node.Size;
            }
            if (expected != archive._blocks.Sum(block => (long)block.UncompressedSize)) throw new Exception("UnityFS nodes do not cover the blocks");
            return archive;
        }

        // streams every node to its own file, setting each listed byte from 0 to 1
        public void Unpack(Stream stream, Func<Node, string> pathFor, Func<Node, List<long>> flagsFor)
        {
            stream.Position = _dataStart;
            var reader = new BinaryReader(stream);
            int nodeIndex = -1;
            long nodeWritten = 0;
            List<long> flags = null;
            int flagIndex = 0;
            FileStream output = null;
            try
            {
                foreach (var block in _blocks)
                {
                    var data = Decompress(reader.ReadBytes(block.CompressedSize), block.UncompressedSize, block.Flags);
                    int position = 0;
                    while (position < data.Length)
                    {
                        while (output == null || nodeWritten == Nodes[nodeIndex].Size)
                        {
                            output?.Dispose();
                            output = null;
                            nodeIndex++;
                            var path = pathFor(Nodes[nodeIndex]);
                            Directory.CreateDirectory(System.IO.Path.GetDirectoryName(path));
                            output = new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.None, 1 << 20);
                            nodeWritten = 0;
                            flags = flagsFor(Nodes[nodeIndex]);
                            flagIndex = 0;
                            if (Nodes[nodeIndex].Size == 0) continue;
                        }

                        int count = (int)Math.Min(data.Length - position, Nodes[nodeIndex].Size - nodeWritten);
                        while (flagIndex < flags.Count && flags[flagIndex] < nodeWritten + count)
                        {
                            int index = position + (int)(flags[flagIndex] - nodeWritten);
                            if (data[index] != 0) throw new Exception($"{Nodes[nodeIndex].Path}: unexpected texture streaming flag at {flags[flagIndex]}");
                            data[index] = 1;
                            flagIndex++;
                        }
                        output.Write(data, position, count);
                        position += count;
                        nodeWritten += count;
                    }
                }
                if (nodeIndex != Nodes.Length - 1 || nodeWritten != Nodes[nodeIndex].Size || flagIndex != flags.Count)
                    throw new Exception("UnityFS unpack ended early");
            }
            finally
            {
                output?.Dispose();
            }
        }

        static byte[] Decompress(byte[] source, int size, int flags)
        {
            switch (flags & 0x3F)
            {
                case 0:
                    if (source.Length != size) throw new Exception("UnityFS block size mismatch");
                    return source;
                case 2:
                case 3:
                    return Lz4Decode(source, size);
                default:
                    throw new Exception($"unsupported UnityFS compression {flags & 0x3F}");
            }
        }

        static byte[] Lz4Decode(byte[] source, int size)
        {
            var destination = new byte[size];
            int s = 0, d = 0;
            while (true)
            {
                int token = source[s++];
                int literals = token >> 4;
                if (literals == 15)
                {
                    int b;
                    do { b = source[s++]; literals += b; } while (b == 255);
                }
                Buffer.BlockCopy(source, s, destination, d, literals);
                s += literals;
                d += literals;
                if (s == source.Length) break;

                int offset = source[s] | source[s + 1] << 8;
                s += 2;
                int length = token & 15;
                if (length == 15)
                {
                    int b;
                    do { b = source[s++]; length += b; } while (b == 255);
                }
                length += 4;
                if (offset == 0 || offset > d) throw new Exception("corrupt LZ4 block");
                if (offset >= length) Buffer.BlockCopy(destination, d - offset, destination, d, length);
                else for (int i = 0; i < length; i++) destination[d + i] = destination[d - offset + i];
                d += length;
            }
            if (d != size) throw new Exception("LZ4 block size mismatch");
            return destination;
        }

        static void Align(Stream stream, int alignment) => stream.Position = (stream.Position + alignment - 1) / alignment * alignment;

        static string ReadCString(BinaryReader reader)
        {
            var bytes = new List<byte>();
            for (byte b = reader.ReadByte(); b != 0; b = reader.ReadByte()) bytes.Add(b);
            return Encoding.UTF8.GetString(bytes.ToArray());
        }

        static int ReadInt16(BinaryReader reader) { var b = reader.ReadBytes(2); return b[0] << 8 | b[1]; }

        static int ReadInt32(BinaryReader reader) { var b = reader.ReadBytes(4); return b[0] << 24 | b[1] << 16 | b[2] << 8 | b[3]; }

        static long ReadInt64(BinaryReader reader) => (long)ReadInt32(reader) << 32 | (uint)ReadInt32(reader);
    }
}
