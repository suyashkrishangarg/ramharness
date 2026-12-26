//! Where a snapshot's bytes are kept.
//!
//! ```text
//! packs/<time>-<process>.pack   the contents one snapshot added, compressed
//! records/<id>                  a checkpoint: when, its label, its manifest
//! known-files                   what the last snapshot found (`known.rs`)
//! ```
//!
//! A content is known by the SHA-256 of its bytes and stored once. A pack is
//! `MAGIC`, one zstd frame per content, a list of what is where, the length
//! of that list and `MAGIC` again; it gets its name when it is whole, so half
//! a pack is never read. What comes out is hashed again: a damaged disk is an
//! error, not a damaged file in the user's project.
//!
//! No other program takes part. Snapshots used to need git, and a computer
//! without it had no undo.

use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::BufReader;
use std::io::BufWriter;
use std::io::Read;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::mpsc::sync_channel;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use sha2::Digest;
use sha2::Sha256;

use crate::error::CheckpointError;
use crate::manifest::Manifest;

const MAGIC: &[u8; 8] = b"RAMPACK1";
const RECORD: &str = "RAMHARNESS-RECORD 1";
/// Fast, and already much smaller than the sources of a project.
const LEVEL: i32 = 1;
/// Larger files are copied through, not held in memory.
const HELD_MAX_BYTES: u64 = 8 << 20;
/// Reading is mostly waiting, so more threads than this gain little.
const MAX_READERS: usize = 8;
/// One line of a pack's list: hash, offset, stored length, real length.
const LINE: usize = 32 + 3 * 8;

type Hash = [u8; 32];

/// What a content is read from.
#[derive(Debug)]
pub(crate) enum Source {
    File {
        path: PathBuf,
        size: u64,
    },
    /// A symlink's target.
    Bytes(Vec<u8>),
}

/// One checkpoint without its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub id: u64,
    /// The hash of the record, which vouches for the manifest and through it
    /// for every file.
    pub commit: String,
    pub created_at_ms: i64,
    pub label: String,
}

#[derive(Debug, Clone, Copy)]
struct Place {
    pack: usize,
    at: u64,
    stored: u64,
    size: u64,
}

/// What lies where, over all packs seen so far.
#[derive(Debug, Default)]
struct Index {
    names: HashSet<OsString>,
    packs: Vec<PathBuf>,
    places: HashMap<Hash, Place>,
}

#[derive(Debug)]
pub(crate) struct Objects {
    dir: PathBuf,
    index: Mutex<Index>,
}

impl Objects {
    pub(crate) fn open(dir: PathBuf) -> Result<Self, CheckpointError> {
        for part in ["packs", "records"] {
            let part = dir.join(part);
            std::fs::create_dir_all(&part).map_err(|error| CheckpointError::io(&part, error))?;
        }
        Ok(Self {
            dir,
            index: Mutex::new(Index::default()),
        })
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether the content is here.
    pub(crate) fn has(&self, blob: &str) -> bool {
        parse(blob).is_some_and(|hash| self.index().places.contains_key(&hash))
    }

    /// The hash of every source, in the same order, without keeping any.
    pub(crate) fn hash(&self, sources: &[Source]) -> Result<Vec<String>, CheckpointError> {
        self.take(sources, false)
    }

    /// Keeps what is not here yet, in one new pack, and returns the hash of
    /// every source in the same order.
    pub(crate) fn put(&self, sources: &[Source]) -> Result<Vec<String>, CheckpointError> {
        self.look_for_new();
        self.take(sources, true)
    }

    fn take(&self, sources: &[Source], keep: bool) -> Result<Vec<String>, CheckpointError> {
        if sources.is_empty() {
            return Ok(Vec::new());
        }
        let mut hashes = vec![String::new(); sources.len()];
        let mut pack = Pack::default();
        let readers = std::thread::available_parallelism()
            .map_or(4, usize::from)
            .clamp(2, MAX_READERS)
            .min(sources.len());
        let next = AtomicUsize::new(0);
        let (send, receive) = sync_channel(readers * 2);
        std::thread::scope(|scope| {
            for _ in 0..readers {
                let (send, next) = (send.clone(), &next);
                scope.spawn(move || {
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(source) = sources.get(at) else {
                            return;
                        };
                        if send.send((at, self.read(source, keep))).is_err() {
                            return;
                        }
                    }
                });
            }
            drop(send);
            // The receiver goes when this ends, so an error frees the readers.
            for (at, read) in receive {
                let mut read = read?;
                if keep && read.new {
                    match (&read.packed, &sources[at]) {
                        (Some(packed), _) => {
                            pack.add(&self.dir, read.hash, read.size, packed)?;
                        }
                        // Read again: what is stored is what the hash is of.
                        (None, Source::File { path, .. }) => {
                            read.hash = pack.copy(&self.dir, path)?;
                        }
                        (None, Source::Bytes(_)) => {}
                    }
                }
                hashes[at] = hex(&read.hash);
            }
            Ok::<(), CheckpointError>(())
        })?;
        if let Some((name, path, places)) = pack.finish(&self.dir)? {
            self.index().add(name, path, places);
        }
        Ok(hashes)
    }

    fn read(&self, source: &Source, keep: bool) -> Result<Taken, CheckpointError> {
        let held;
        let bytes = match source {
            Source::Bytes(bytes) => bytes,
            Source::File { path, size } if *size > HELD_MAX_BYTES => {
                let mut sum = Summed::new(std::io::sink());
                let file = File::open(path).map_err(|error| CheckpointError::io(path, error))?;
                std::io::copy(&mut BufReader::with_capacity(1 << 20, file), &mut sum)
                    .map_err(|error| CheckpointError::io(path, error))?;
                let (hash, size) = sum.done();
                return Ok(Taken {
                    hash,
                    size,
                    new: !self.index().places.contains_key(&hash),
                    packed: None,
                });
            }
            Source::File { path, .. } => {
                held = std::fs::read(path).map_err(|error| CheckpointError::io(path, error))?;
                &held
            }
        };
        let hash: Hash = Sha256::digest(bytes).into();
        let new = !self.index().places.contains_key(&hash);
        let packed = (keep && new)
            .then(|| zstd::bulk::compress(bytes, LEVEL))
            .transpose()
            .map_err(|error| CheckpointError::io("<pack>", error))?;
        Ok(Taken {
            hash,
            size: bytes.len() as u64,
            new,
            packed,
        })
    }

    /// Reads contents back; keeps the packs it reads from open.
    pub(crate) fn reader(&self) -> Reader<'_> {
        self.look_for_new();
        Reader {
            objects: self,
            open: HashMap::new(),
        }
    }

    /// Packs another process, or a session before, left here. One that cannot
    /// be read is passed over: its contents count as not here.
    pub(crate) fn look_for_new(&self) {
        let packs = self.dir.join("packs");
        let mut index = self.index();
        for entry in std::fs::read_dir(packs).into_iter().flatten().flatten() {
            let (name, path) = (entry.file_name(), entry.path());
            if index.names.contains(&name) || path.extension().is_none_or(|ext| ext != "pack") {
                continue;
            }
            if let Some(places) = contents(&path) {
                index.add(name, path, places);
            }
        }
    }

    fn index(&self) -> MutexGuard<'_, Index> {
        // Every change to the index is whole.
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The ids of all checkpoints, oldest first.
    pub(crate) fn ids(&self) -> Result<Vec<u64>, CheckpointError> {
        let dir = self.dir.join("records");
        let entries = std::fs::read_dir(&dir).map_err(|error| CheckpointError::io(&dir, error))?;
        let mut ids: Vec<u64> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect();
        ids.sort_unstable();
        Ok(ids)
    }

    /// Writes a checkpoint down under `id`, or under the next free number
    /// when another process was faster.
    pub(crate) fn record(
        &self,
        mut id: u64,
        seconds: i64,
        label: &str,
        manifest: &Manifest,
    ) -> Result<Record, CheckpointError> {
        let mut text = format!("{RECORD}\n{seconds}\n{label}\n").into_bytes();
        text.extend(manifest.encode());
        let fail = |error| CheckpointError::io("<record>", error);
        let packed = zstd::bulk::compress(&text, LEVEL).map_err(fail)?;
        loop {
            // The temporary name is no number, so it is never listed.
            let mut file =
                tempfile::NamedTempFile::new_in(self.dir.join("records")).map_err(fail)?;
            file.write_all(&packed)
                .and_then(|()| file.as_file().sync_all())
                .map_err(fail)?;
            match file.persist_noclobber(self.path_of(id)) {
                Ok(_) => break,
                Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                    id = id.checked_add(1).ok_or_else(|| {
                        CheckpointError::Corrupt("checkpoint id overflow".to_string())
                    })?;
                }
                Err(error) => return Err(fail(error.error)),
            }
        }
        Ok(Record {
            id,
            commit: hex(&Sha256::digest(&text).into()),
            created_at_ms: seconds.saturating_mul(1000),
            label: label.to_string(),
        })
    }

    /// One checkpoint, or `None` when there is none with this id.
    pub(crate) fn load(&self, id: u64) -> Result<Option<(Record, Manifest)>, CheckpointError> {
        let path = self.path_of(id);
        let packed = match std::fs::read(&path) {
            Ok(packed) => packed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(CheckpointError::io(&path, error)),
        };
        let bad = || CheckpointError::Corrupt(format!("checkpoint {id} cannot be read"));
        let text = zstd::stream::decode_all(packed.as_slice()).map_err(|_| bad())?;
        let mut parts = text.splitn(4, |byte| *byte == b'\n');
        let mut line = || parts.next().and_then(|line| std::str::from_utf8(line).ok());
        if line() != Some(RECORD) {
            return Err(bad());
        }
        let seconds: i64 = line().and_then(|line| line.parse().ok()).ok_or_else(bad)?;
        let label = line().ok_or_else(bad)?.to_string();
        let manifest = Manifest::decode(parts.next().ok_or_else(bad)?)?;
        let record = Record {
            id,
            commit: hex(&Sha256::digest(&text).into()),
            created_at_ms: seconds.saturating_mul(1000),
            label,
        };
        Ok(Some((record, manifest)))
    }

    fn path_of(&self, id: u64) -> PathBuf {
        self.dir.join("records").join(id.to_string())
    }
}

/// A source after it was read.
struct Taken {
    hash: Hash,
    size: u64,
    new: bool,
    /// The compressed bytes, when it is new and was held in memory.
    packed: Option<Vec<u8>>,
}

impl Index {
    fn add(&mut self, name: OsString, path: PathBuf, places: Vec<(Hash, Place)>) {
        if !self.names.insert(name) {
            return;
        }
        let pack = self.packs.len();
        self.packs.push(path);
        for (hash, place) in places {
            self.places.entry(hash).or_insert(Place { pack, ..place });
        }
    }
}

/// A pack being written. No file is made before there is a content for it.
#[derive(Default)]
struct Pack {
    file: Option<BufWriter<tempfile::NamedTempFile>>,
    at: u64,
    places: Vec<(Hash, Place)>,
    held: HashSet<Hash>,
}

type Finished = (OsString, PathBuf, Vec<(Hash, Place)>);

impl Pack {
    fn file(
        &mut self,
        dir: &Path,
    ) -> Result<&mut BufWriter<tempfile::NamedTempFile>, CheckpointError> {
        let file = match self.file.take() {
            Some(file) => file,
            None => {
                let packs = dir.join("packs");
                let file = tempfile::NamedTempFile::new_in(&packs)
                    .map_err(|error| CheckpointError::io(&packs, error))?;
                let mut file = BufWriter::with_capacity(1 << 20, file);
                file.write_all(MAGIC).map_err(broken)?;
                self.at = MAGIC.len() as u64;
                file
            }
        };
        Ok(self.file.insert(file))
    }

    fn note(&mut self, hash: Hash, size: u64, stored: u64) {
        let place = Place {
            pack: 0,
            at: self.at,
            stored,
            size,
        };
        self.at += stored;
        if self.held.insert(hash) {
            self.places.push((hash, place));
        }
    }

    fn add(
        &mut self,
        dir: &Path,
        hash: Hash,
        size: u64,
        packed: &[u8],
    ) -> Result<(), CheckpointError> {
        if self.held.contains(&hash) {
            return Ok(());
        }
        self.file(dir)?.write_all(packed).map_err(broken)?;
        self.note(hash, size, packed.len() as u64);
        Ok(())
    }

    /// Copies a large file in and returns the hash of what was read.
    fn copy(&mut self, dir: &Path, path: &Path) -> Result<Hash, CheckpointError> {
        let from = File::open(path).map_err(|error| CheckpointError::io(path, error))?;
        let stored = Counted {
            to: self.file(dir)?,
            bytes: 0,
        };
        let encoder = zstd::Encoder::new(stored, LEVEL).map_err(broken)?;
        let mut sum = Summed::new(encoder);
        std::io::copy(&mut BufReader::with_capacity(1 << 20, from), &mut sum)
            .map_err(|error| CheckpointError::io(path, error))?;
        let Summed { to, hash, bytes } = sum;
        let stored = to.finish().map_err(broken)?.bytes;
        let hash = hash.finalize().into();
        self.note(hash, bytes, stored);
        Ok(hash)
    }

    /// Writes the list and gives the pack its name; `None` for no contents.
    fn finish(mut self, dir: &Path) -> Result<Option<Finished>, CheckpointError> {
        let Some(mut file) = self.file.take() else {
            return Ok(None);
        };
        let mut list = Vec::with_capacity(self.places.len() * LINE + 16);
        for (hash, place) in &self.places {
            list.extend_from_slice(hash);
            for number in [place.at, place.stored, place.size] {
                list.extend_from_slice(&number.to_le_bytes());
            }
        }
        let length = list.len() as u64;
        list.extend_from_slice(&length.to_le_bytes());
        list.extend_from_slice(MAGIC);
        file.write_all(&list).map_err(broken)?;
        let file = file
            .into_inner()
            .map_err(|error| broken(error.into_error()))?;
        file.as_file().sync_all().map_err(broken)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let name = OsString::from(format!("{now:x}-{:x}.pack", std::process::id()));
        let path = dir.join("packs").join(&name);
        file.persist_noclobber(&path)
            .map_err(|error| CheckpointError::io(&path, error.error))?;
        Ok(Some((name, path, self.places)))
    }
}

/// The list at the end of a pack, or `None` when the file is no whole pack.
fn contents(path: &Path) -> Option<Vec<(Hash, Place)>> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let tail_at = length.checked_sub(16)?;
    file.seek(SeekFrom::Start(tail_at)).ok()?;
    let mut tail = [0u8; 16];
    file.read_exact(&mut tail).ok()?;
    if &tail[8..] != MAGIC {
        return None;
    }
    let size = number(&tail[..8])?;
    let list_at = tail_at.checked_sub(size)?;
    file.seek(SeekFrom::Start(list_at)).ok()?;
    let mut list = vec![0u8; usize::try_from(size).ok()?];
    file.read_exact(&mut list).ok()?;
    let (lines, []) = list.as_chunks::<LINE>() else {
        return None;
    };
    lines
        .iter()
        .map(|line| {
            let place = Place {
                pack: 0,
                at: number(&line[32..40])?,
                stored: number(&line[40..48])?,
                size: number(&line[48..56])?,
            };
            Some((line[..32].try_into().ok()?, place))
        })
        .collect()
}

fn number(bytes: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

/// Reads contents back. See [`Objects::reader`].
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    objects: &'a Objects,
    open: HashMap<usize, File>,
}

impl Reader<'_> {
    /// Writes one content to `to`, checking that it is what it was.
    pub(crate) fn copy(&mut self, blob: &str, to: &mut impl Write) -> Result<(), CheckpointError> {
        let missing = || CheckpointError::Corrupt(format!("content {blob} is not in the store"));
        let hash = parse(blob).ok_or_else(missing)?;
        let (place, path) = {
            let index = self.objects.index();
            let place = *index.places.get(&hash).ok_or_else(missing)?;
            (place, index.packs[place.pack].clone())
        };
        let fail = |error| CheckpointError::io(&path, error);
        let file = match self.open.entry(place.pack) {
            std::collections::hash_map::Entry::Occupied(open) => open.into_mut(),
            std::collections::hash_map::Entry::Vacant(new) => {
                new.insert(File::open(&path).map_err(fail)?)
            }
        };
        file.seek(SeekFrom::Start(place.at)).map_err(fail)?;
        let mut from = zstd::Decoder::new(file.take(place.stored)).map_err(fail)?;
        let mut sum = Summed::new(to);
        std::io::copy(&mut from, &mut sum).map_err(fail)?;
        if sum.done() != (hash, place.size) {
            return Err(CheckpointError::Corrupt(format!(
                "content {blob} was damaged in the store"
            )));
        }
        Ok(())
    }
}

/// Hashes and counts what goes through.
struct Summed<W> {
    to: W,
    hash: Sha256,
    bytes: u64,
}

impl<W: Write> Summed<W> {
    fn new(to: W) -> Self {
        Self {
            to,
            hash: Sha256::new(),
            bytes: 0,
        }
    }

    fn done(self) -> (Hash, u64) {
        (self.hash.finalize().into(), self.bytes)
    }
}

impl<W: Write> Write for Summed<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.to.write(bytes)?;
        self.hash.update(&bytes[..written]);
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

struct Counted<W> {
    to: W,
    bytes: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.to.write(bytes)?;
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

fn broken(error: std::io::Error) -> CheckpointError {
    CheckpointError::io("<pack>", error)
}

fn hex(hash: &Hash) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse(blob: &str) -> Option<Hash> {
    if blob.len() != 64 || !blob.is_ascii() {
        return None;
    }
    let mut hash = [0u8; 32];
    for (at, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&blob[at * 2..at * 2 + 2], 16).ok()?;
    }
    Some(hash)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn store() -> (tempfile::TempDir, Objects) {
        let dir = tempfile::tempdir().expect("dir");
        let objects = Objects::open(dir.path().join("store")).expect("open");
        (dir, objects)
    }

    fn back(objects: &Objects, blob: &str) -> Result<Vec<u8>, CheckpointError> {
        let mut bytes = Vec::new();
        objects.reader().copy(blob, &mut bytes)?;
        Ok(bytes)
    }

    fn packs(objects: &Objects) -> Vec<PathBuf> {
        let packs = std::fs::read_dir(objects.dir.join("packs")).expect("packs");
        packs.flatten().map(|entry| entry.path()).collect()
    }

    #[test]
    fn contents_come_back_and_are_kept_once() {
        let (dir, objects) = store();
        let large: Vec<u8> = (0..HELD_MAX_BYTES + 9).map(|n| (n % 251) as u8).collect();
        let path = dir.path().join("large");
        std::fs::write(&path, &large).expect("large");
        let file = || Source::File {
            path: path.clone(),
            size: large.len() as u64,
        };
        let sources = [
            Source::Bytes(Vec::new()),
            Source::Bytes(b"\r\n\0\xff".to_vec()),
            file(),
            Source::Bytes(b"\r\n\0\xff".to_vec()),
        ];
        let blobs = objects.put(&sources).expect("put");
        assert_eq!(blobs[1], blobs[3]);
        assert_eq!(objects.hash(&sources).expect("hash"), blobs);
        // A second session finds them all and adds no pack.
        let again = Objects::open(objects.dir).expect("open");
        assert_eq!(again.put(&sources).expect("put"), blobs);
        assert_eq!(packs(&again).len(), 1);
        assert_eq!(back(&again, &blobs[0]).expect("empty"), b"");
        assert_eq!(back(&again, &blobs[1]).expect("bytes"), b"\r\n\0\xff");
        assert!(back(&again, &blobs[2]).expect("large") == large);
        assert!(again.has(&blobs[2]) && !again.has(&"0".repeat(64)));
    }

    #[test]
    fn a_damaged_or_half_pack_is_never_taken_for_a_file() {
        let (_dir, objects) = store();
        let blobs = objects
            .put(&[Source::Bytes(b"the user's work".repeat(9))])
            .expect("put");
        let pack = packs(&objects).remove(0);
        let whole = std::fs::read(&pack).expect("pack");
        let mut damaged = whole.clone();
        damaged[MAGIC.len() + 12] ^= 0x40;
        std::fs::write(&pack, &damaged).expect("damage");
        assert!(back(&objects, &blobs[0]).is_err());
        std::fs::write(&pack, &whole[..whole.len() - 1]).expect("cut");
        let again = Objects::open(objects.dir).expect("open");
        assert!(back(&again, &blobs[0]).is_err());
        // Its content counts as new, so the next snapshot has it again.
        let source = Source::Bytes(b"the user's work".repeat(9));
        assert_eq!(again.put(&[source]).expect("put"), blobs);
        assert_eq!(
            back(&again, &blobs[0]).expect("back"),
            b"the user's work".repeat(9)
        );
    }

    #[test]
    fn a_taken_number_moves_on_and_a_record_reads_back() {
        let (_dir, objects) = store();
        let manifest = Manifest::new(Vec::new(), vec!["empty".to_string()]).expect("manifest");
        let first = objects.record(1, 7, "one", &manifest).expect("first");
        let second = objects.record(1, 8, "two", &manifest).expect("second");
        assert_eq!((first.id, second.id), (1, 2));
        assert_eq!(objects.ids().expect("ids"), [1, 2]);
        assert_eq!(objects.load(2).expect("load"), Some((second, manifest)));
        assert_eq!(objects.load(3).expect("load"), None);
    }
}
