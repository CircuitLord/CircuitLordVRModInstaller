use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;

use crate::bigwalk::DATA_DIR;
use crate::fs_util::lexical_full;
use crate::{platform, repo};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct Rules {
    bundle_size: u64,
    bundle_sha256: String,
    files: Vec<RulesFile>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RulesFile {
    path: String,
    flags: Vec<u64>,
}

#[derive(PartialEq, Debug)]
pub enum TextureStreamingResult {
    Patched,
    AlreadyPatched,
    NotInstalled,
    UnsupportedGameVersion,
    NotEnoughDisk,
}

// unpacks data.unity3d to loose player files with m_StreamingMipmaps set so Big Walk VR can stream texture mips
const FILE_LIST: &str = "BigWalkVR-texture-streaming.txt";
const DISK_MARGIN: u64 = 1 << 30;

fn data_path(game: &Path) -> PathBuf {
    game.join(DATA_DIR)
}

fn bundle_path(game: &Path) -> PathBuf {
    data_path(game).join("data.unity3d")
}

fn rules_path(game: &Path) -> PathBuf {
    game.join("BepInEx").join("plugins").join("BigWalkVR").join("texture-streaming.json")
}

pub fn needs_patch(game: &Path) -> bool {
    rules_path(game).is_file() && bundle_path(game).is_file()
}

pub fn apply(game: &Path) -> Result<TextureStreamingResult> {
    if !rules_path(game).is_file() {
        return Ok(TextureStreamingResult::NotInstalled);
    }
    let bundle_path = bundle_path(game);
    if !bundle_path.is_file() {
        return Ok(TextureStreamingResult::AlreadyPatched);
    }
    let rules: Rules = serde_json::from_str(&fs::read_to_string(rules_path(game))?)?;
    if fs::metadata(&bundle_path)?.len() != rules.bundle_size || repo::sha256_file(&bundle_path)? != rules.bundle_sha256 {
        return Ok(TextureStreamingResult::UnsupportedGameVersion);
    }

    let flags: HashMap<&str, &Vec<u64>> = rules.files.iter().map(|file| (file.path.as_str(), &file.flags)).collect();
    let data = data_path(game);
    {
        let mut bundle = BufReader::with_capacity(1 << 20, File::open(&bundle_path)?);
        let archive = UnityFsArchive::read(&mut bundle)?;
        let unpacked: u64 = archive.nodes.iter().map(|node| node.size).sum();
        if platform::free_space(&data)? < unpacked + DISK_MARGIN {
            return Ok(TextureStreamingResult::NotEnoughDisk);
        }
        // record the files first so uninstall can clean up an interrupted unpack
        let newline = if cfg!(windows) { "\r\n" } else { "\n" };
        let list: String = archive.nodes.iter().map(|node| format!("{}{newline}", node.path)).collect();
        fs::write(data.join(FILE_LIST), list)?;
        archive.unpack(&mut bundle, |node| data.join(node.path.replace('/', &MAIN_SEPARATOR.to_string())), |node| flags.get(node.path.as_str()).map(|flags| flags.as_slice()).ok_or_else(|| anyhow!("{}: missing texture streaming rules", node.path)))?;
    }

    // Unity prefers data.unity3d over loose files, so it goes last
    fs::remove_file(&bundle_path)?;
    Ok(TextureStreamingResult::Patched)
}

// returns true when the game needs a Steam file verification to get data.unity3d back
pub fn remove(game: &Path) -> Result<bool> {
    let data = data_path(game);
    let list_path = data.join(FILE_LIST);
    let Ok(list) = fs::read_to_string(&list_path) else { return Ok(false) };
    let root = lexical_full(&data).to_string_lossy().to_lowercase() + &MAIN_SEPARATOR.to_string();
    for relative in list.lines().filter(|line| !line.is_empty()) {
        let path = lexical_full(&data.join(relative));
        if !path.to_string_lossy().to_lowercase().starts_with(&root) {
            bail!("texture streaming file list escapes the game data folder: {relative}");
        }
        if path.is_file() {
            fs::remove_file(path)?;
        }
    }
    fs::remove_file(list_path)?;
    Ok(!bundle_path(game).exists())
}

struct Node {
    offset: u64,
    size: u64,
    path: String,
}

struct Block {
    uncompressed_size: u32,
    compressed_size: u32,
    flags: u32,
}

// reads Unity's UnityFS asset bundle format with uncompressed or LZ4 blocks
struct UnityFsArchive {
    blocks: Vec<Block>,
    data_start: u64,
    nodes: Vec<Node>,
}

const BLOCK_INFO_NEED_PADDING_AT_START: u32 = 0x200;
const BLOCKS_INFO_AT_THE_END: u32 = 0x80;

impl UnityFsArchive {
    fn read<R: Read + Seek>(stream: &mut R) -> Result<UnityFsArchive> {
        if read_cstring(stream)? != "UnityFS" {
            bail!("data.unity3d is not a UnityFS bundle");
        }
        if read_u32(stream)? < 7 {
            bail!("unsupported UnityFS version");
        }
        read_cstring(stream)?;
        read_cstring(stream)?;
        read_u64(stream)?;
        let compressed_info_size = read_u32(stream)?;
        let uncompressed_info_size = read_u32(stream)?;
        let flags = read_u32(stream)?;
        if flags & BLOCKS_INFO_AT_THE_END != 0 {
            bail!("unsupported UnityFS block info layout");
        }
        align(stream, 16)?;

        let info = decompress(read_bytes(stream, compressed_info_size as usize)?, uncompressed_info_size as usize, flags)?;
        let mut info = std::io::Cursor::new(info);
        read_bytes(&mut info, 16)?;
        let block_count = read_u32(&mut info)?;
        let mut blocks = Vec::new();
        for _ in 0..block_count {
            blocks.push(Block { uncompressed_size: read_u32(&mut info)?, compressed_size: read_u32(&mut info)?, flags: read_u16(&mut info)? as u32 });
        }
        let node_count = read_u32(&mut info)?;
        let mut nodes = Vec::new();
        for _ in 0..node_count {
            let offset = read_u64(&mut info)?;
            let size = read_u64(&mut info)?;
            read_u32(&mut info)?;
            nodes.push(Node { offset, size, path: read_cstring(&mut info)? });
        }

        if flags & BLOCK_INFO_NEED_PADDING_AT_START != 0 {
            align(stream, 16)?;
        }
        let data_start = stream.stream_position()?;

        let mut expected = 0;
        for node in &nodes {
            if node.offset != expected {
                bail!("UnityFS nodes are not contiguous");
            }
            expected += node.size;
        }
        if expected != blocks.iter().map(|block| block.uncompressed_size as u64).sum::<u64>() {
            bail!("UnityFS nodes do not cover the blocks");
        }
        Ok(UnityFsArchive { blocks, data_start, nodes })
    }

    // streams every node to its own file, setting each listed byte from 0 to 1
    fn unpack<'a, R: Read + Seek>(&self, stream: &mut R, path_for: impl Fn(&Node) -> PathBuf, flags_for: impl Fn(&Node) -> Result<&'a [u64]>) -> Result<()> {
        stream.seek(SeekFrom::Start(self.data_start))?;
        let mut node_index: isize = -1;
        let mut node_written = 0u64;
        let mut flags: &[u64] = &[];
        let mut flag_index = 0;
        let mut output: Option<BufWriter<File>> = None;
        for block in &self.blocks {
            let mut data = decompress(read_bytes(stream, block.compressed_size as usize)?, block.uncompressed_size as usize, block.flags)?;
            let mut position = 0usize;
            while position < data.len() {
                while output.is_none() || node_written == self.nodes[node_index as usize].size {
                    if let Some(mut finished) = output.take() {
                        finished.flush()?;
                    }
                    node_index += 1;
                    let node = self.nodes.get(node_index as usize).ok_or_else(|| anyhow!("UnityFS data runs past its nodes"))?;
                    let path = path_for(node);
                    fs::create_dir_all(path.parent().unwrap())?;
                    output = Some(BufWriter::with_capacity(1 << 20, File::create(path)?));
                    node_written = 0;
                    flags = flags_for(node)?;
                    flag_index = 0;
                }
                let node = &self.nodes[node_index as usize];
                let count = (data.len() - position).min((node.size - node_written) as usize);
                while flag_index < flags.len() && flags[flag_index] < node_written + count as u64 {
                    let index = position + (flags[flag_index] - node_written) as usize;
                    if data[index] != 0 {
                        bail!("{}: unexpected texture streaming flag at {}", node.path, flags[flag_index]);
                    }
                    data[index] = 1;
                    flag_index += 1;
                }
                output.as_mut().unwrap().write_all(&data[position..position + count])?;
                position += count;
                node_written += count as u64;
            }
        }
        if let Some(mut finished) = output.take() {
            finished.flush()?;
        }
        if node_index != self.nodes.len() as isize - 1 || node_written != self.nodes[node_index as usize].size || flag_index != flags.len() {
            bail!("UnityFS unpack ended early");
        }
        Ok(())
    }
}

fn decompress(source: Vec<u8>, size: usize, flags: u32) -> Result<Vec<u8>> {
    match flags & 0x3F {
        0 => {
            if source.len() != size {
                bail!("UnityFS block size mismatch");
            }
            Ok(source)
        }
        2 | 3 => Ok(lz4_flex::block::decompress(&source, size).map_err(|error| anyhow!("corrupt LZ4 block: {error}"))?),
        other => bail!("unsupported UnityFS compression {other}"),
    }
}

fn align<S: Seek>(stream: &mut S, alignment: u64) -> Result<()> {
    let position = stream.stream_position()?;
    stream.seek(SeekFrom::Start(position.div_ceil(alignment) * alignment))?;
    Ok(())
}

fn read_bytes<R: Read>(reader: &mut R, count: usize) -> Result<Vec<u8>> {
    let mut buffer = vec![0; count];
    reader.read_exact(&mut buffer)?;
    Ok(buffer)
}

fn read_cstring<R: Read>(reader: &mut R) -> Result<String> {
    let mut bytes = Vec::new();
    let mut byte = [0u8];
    loop {
        reader.read_exact(&mut byte)?;
        if byte[0] == 0 {
            break;
        }
        bytes.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn read_u16<R: Read>(reader: &mut R) -> Result<u16> {
    let mut buffer = [0u8; 2];
    reader.read_exact(&mut buffer)?;
    Ok(u16::from_be_bytes(buffer))
}

fn read_u32<R: Read>(reader: &mut R) -> Result<u32> {
    let mut buffer = [0u8; 4];
    reader.read_exact(&mut buffer)?;
    Ok(u32::from_be_bytes(buffer))
}

fn read_u64<R: Read>(reader: &mut R) -> Result<u64> {
    let mut buffer = [0u8; 8];
    reader.read_exact(&mut buffer)?;
    Ok(u64::from_be_bytes(buffer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cstring(text: &str) -> Vec<u8> {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        bytes
    }

    // two nodes in one uncompressed block and one LZ4 block
    fn bundle() -> Vec<u8> {
        let first = b"ababababXY".to_vec();
        let second = vec![0u8, b'Z', 0];
        let block_two = lz4_flex::block::compress(&second);
        let mut info = vec![0u8; 16];
        info.extend(2u32.to_be_bytes());
        info.extend((first.len() as u32).to_be_bytes());
        info.extend((first.len() as u32).to_be_bytes());
        info.extend(0u16.to_be_bytes());
        info.extend((second.len() as u32).to_be_bytes());
        info.extend((block_two.len() as u32).to_be_bytes());
        info.extend(2u16.to_be_bytes());
        info.extend(2u32.to_be_bytes());
        for (offset, size, path) in [(0u64, first.len() as u64, "first"), (first.len() as u64, second.len() as u64, "Resources/second")] {
            info.extend(offset.to_be_bytes());
            info.extend(size.to_be_bytes());
            info.extend(0u32.to_be_bytes());
            info.extend(cstring(path));
        }
        let mut bytes = cstring("UnityFS");
        bytes.extend(7u32.to_be_bytes());
        bytes.extend(cstring("5.x.x"));
        bytes.extend(cstring("2022.3"));
        bytes.extend(0u64.to_be_bytes());
        bytes.extend((info.len() as u32).to_be_bytes());
        bytes.extend((info.len() as u32).to_be_bytes());
        bytes.extend(0u32.to_be_bytes());
        while bytes.len() % 16 != 0 {
            bytes.push(0);
        }
        bytes.extend(info);
        bytes.extend(first);
        bytes.extend(block_two);
        bytes
    }

    #[test]
    fn patches_and_removes() {
        let game = std::env::temp_dir().join(format!("texture-streaming-{}", std::process::id()));
        let data = game.join(DATA_DIR);
        fs::create_dir_all(&data).unwrap();
        let bundle_bytes = bundle();
        fs::write(data.join("data.unity3d"), &bundle_bytes).unwrap();
        fs::create_dir_all(rules_path(&game).parent().unwrap()).unwrap();
        let sha = repo::hex(&sha2::Digest::finalize(<sha2::Sha256 as sha2::Digest>::new_with_prefix(&bundle_bytes)));
        let rules = |sha: &str| format!(r#"{{"bundleSize":{},"bundleSha256":"{sha}","files":[{{"path":"first","flags":[]}},{{"path":"Resources/second","flags":[0,2]}}]}}"#, bundle_bytes.len());
        fs::write(rules_path(&game), rules("bad")).unwrap();
        assert_eq!(apply(&game).unwrap(), TextureStreamingResult::UnsupportedGameVersion);
        fs::write(rules_path(&game), rules(&sha)).unwrap();
        assert_eq!(apply(&game).unwrap(), TextureStreamingResult::Patched);
        assert_eq!(fs::read(data.join("first")).unwrap(), b"ababababXY");
        assert_eq!(fs::read(data.join("Resources").join("second")).unwrap(), [1, b'Z', 1]);
        assert!(!data.join("data.unity3d").exists());
        assert_eq!(apply(&game).unwrap(), TextureStreamingResult::AlreadyPatched);
        assert!(remove(&game).unwrap());
        assert!(!data.join("first").exists() && !data.join("Resources").join("second").exists());
        assert!(!remove(&game).unwrap());
        fs::remove_dir_all(game).unwrap();
    }
}
