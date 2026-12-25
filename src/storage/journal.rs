//! `sessions.journal`: what changed since `sessions.json` was last written.
//!
//! The file is a header naming its base (length and BLAKE3 of `sessions.json`), then one record per
//! save: `[payload length][BLAKE3 of the payload][JSON payload]`. A record holds the session order
//! and, for every changed session, its fields plus only the entries that changed. Loading replays
//! the records on top of the base and stops at the first one that is torn or bad. A journal that
//! names another base is never applied: mu died between renaming a new base and dropping the
//! journal, so the base already has everything.

use super::chunk_cache::{ChunkFingerprint, SessionMeta, fingerprint_entries};
use super::*;
use serde_json::value::RawValue;

const MAGIC: &[u8; 8] = b"mujrnl1\n";
const HEADER_LEN: usize = 8 + 8 + 32;
const FRAME_LEN: usize = 8 + 32;
/// The base is rewritten once the journal passes half the base, within these limits. Folding holds
/// the base, the journal and the sessions in it in memory, so the journal may not grow with the base.
const COMPACT_MIN: u64 = 8 * 1024 * 1024;
const COMPACT_MAX: u64 = 32 * 1024 * 1024;

/// What the files say about one session, as fingerprints.
pub(super) struct SessionPrint {
    meta: blake3::Hash,
    research: blake3::Hash,
    entries: Vec<ChunkFingerprint>,
}

/// The base and the good part of its journal, as this process last read or wrote them.
#[derive(Clone)]
pub(super) struct BaseFile {
    len: u64,
    hash: blake3::Hash,
    modified: Option<std::time::SystemTime>,
    /// 0 = no journal for this base yet.
    pub(super) journal_len: u64,
    pub(super) compact_at: u64,
}

/// What the next save is compared against. `file` is `None` when that is not known for sure, and
/// then the next save rewrites the base.
#[derive(Default)]
pub(super) struct OnDisk {
    pub(super) sessions: BTreeMap<String, Arc<SessionPrint>>,
    order: Vec<String>,
    pub(super) file: Option<BaseFile>,
}

impl OnDisk {
    pub(super) fn with_unknown_files(&self) -> Self {
        Self { sessions: self.sessions.clone(), order: self.order.clone(), file: None }
    }
}

impl BaseFile {
    pub(super) fn new(len: u64, hash: blake3::Hash, modified: Option<std::time::SystemTime>) -> Self {
        Self { len, hash, modified, journal_len: 0, compact_at: (len / 2).clamp(COMPACT_MIN, COMPACT_MAX) }
    }

    fn header(&self) -> [u8; HEADER_LEN] {
        let mut h = [0; HEADER_LEN];
        h[..8].copy_from_slice(MAGIC);
        h[8..16].copy_from_slice(&self.len.to_le_bytes());
        h[16..].copy_from_slice(self.hash.as_bytes());
        h
    }

    /// False when something else replaced the base since: appending to its journal would be lost.
    fn untouched(&self, path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|m| m.len() == self.len && m.modified().ok() == self.modified)
    }
}

pub(super) fn journal_path(path: &Path) -> PathBuf {
    path.with_extension("journal")
}

#[derive(Serialize)]
struct RecordRef<'a> {
    order: &'a [String],
    sessions: Vec<PatchRef<'a>>,
}

#[derive(Serialize)]
struct PatchRef<'a> {
    /// A `Session` without entries, and without `research` when `keep_research` is set.
    meta: SessionMeta<'a>,
    keep_research: bool,
    /// Entry count after this save; `entries[n]` goes to index `at[n]`.
    len: usize,
    at: Vec<usize>,
    entries: Vec<&'a FlightEntry>,
}

#[derive(Deserialize)]
struct Record {
    order: Vec<String>,
    sessions: Vec<Patch>,
}

#[derive(Deserialize)]
struct Patch {
    meta: Session,
    keep_research: bool,
    len: usize,
    at: Vec<usize>,
    entries: Vec<FlightEntry>,
}

/// Just the id of a serialized session.
#[derive(Deserialize)]
struct Head {
    id: String,
}

/// Which sessions a record changes.
#[derive(Deserialize)]
struct RecordIds {
    sessions: Vec<PatchId>,
}

#[derive(Deserialize)]
struct PatchId {
    meta: Head,
}

/// The base with every session still as text.
#[derive(Deserialize)]
struct RawFile<'a> {
    #[serde(borrow)]
    sessions: Vec<&'a RawValue>,
}

/// A session on its way from the old base to the new one.
#[derive(Serialize)]
#[serde(untagged)]
enum Folded<'a> {
    Kept(&'a RawValue),
    Changed(Box<Session>),
}

/// One session as the next save sees it: its fields, and the entries the files do not have.
pub(super) struct Changed<'a> {
    id: &'a str,
    meta: SessionMeta<'a>,
    /// Fingerprints of all its entries.
    prints: Vec<ChunkFingerprint>,
    at: Vec<usize>,
    entries: Vec<&'a FlightEntry>,
}

/// Fingerprints every entry of `sessions`. This also runs on the UI thread, over megabytes, so a
/// long history is split over a few threads.
fn fingerprint_all(sessions: &[&Session]) -> Vec<Vec<ChunkFingerprint>> {
    const WORTH_A_THREAD: usize = 32;
    let all: Vec<&FlightEntry> = sessions.iter().flat_map(|s| &s.entries).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(&e) = all.get(i) else { return out };
            out.push((i, fingerprint_entries(std::slice::from_ref(e))));
        }
    };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let helpers = (all.len() / WORTH_A_THREAD).min(cores / 2).min(7);
    let mut prints = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..helpers).map(|_| scope.spawn(work)).collect();
        let mut out = work();
        for h in handles {
            out.extend(h.join().expect("fingerprinting does not panic"));
        }
        out
    });
    prints.sort_unstable_by_key(|(i, _)| *i);
    let mut prints = prints.into_iter().map(|(_, print)| print);
    sessions.iter().map(|s| prints.by_ref().take(s.entries.len()).collect()).collect()
}

/// Which of `prints` the files do not have at the same place.
fn new_at(prints: &[ChunkFingerprint], prev: Option<&Arc<SessionPrint>>) -> Vec<usize> {
    let old = prev.map(|p| p.entries.as_slice()).unwrap_or(&[]);
    (0..prints.len()).filter(|&i| old.get(i) != Some(&prints[i])).collect()
}

pub(super) fn changed<'a>(sessions: &[&'a Session], prev: &OnDisk) -> Vec<Changed<'a>> {
    let prints = fingerprint_all(sessions);
    let with = |(s, prints): (&&'a Session, Vec<_>)| {
        let s: &'a Session = s;
        let at = new_at(&prints, prev.sessions.get(&s.id));
        let entries = at.iter().map(|&i| &s.entries[i]).collect();
        Changed { id: &s.id, meta: SessionMeta::new(s), prints, at, entries }
    };
    sessions.iter().zip(prints).map(with).collect()
}

/// What changed since the last save, copied out of the live sessions on the UI thread for the
/// background save. Only worth anything while the files are still at `base`.
pub struct Snapshot {
    pub(super) base: Arc<OnDisk>,
    pub(super) order: Vec<String>,
    /// Each with only its new entries, all its fingerprints, and where those entries go.
    sessions: Vec<(Session, Vec<ChunkFingerprint>, Vec<usize>)>,
}

impl Snapshot {
    pub(super) fn take(base: Arc<OnDisk>, order: Vec<String>, dirty: &[&Session]) -> Self {
        let sessions = dirty
            .iter()
            .zip(fingerprint_all(dirty))
            .map(|(s, prints)| {
                let at = new_at(&prints, base.sessions.get(&s.id));
                let entries = at.iter().map(|&i| snapshot_entry(&s.entries[i])).collect();
                (snapshot_with(s, entries), prints, at)
            })
            .collect();
        Self { base, order, sessions }
    }

    pub(super) fn changed(&self) -> Vec<Changed<'_>> {
        self.sessions
            .iter()
            .map(|(s, prints, at)| Changed {
                id: &s.id,
                meta: SessionMeta::new(s),
                prints: prints.clone(),
                at: at.clone(),
                entries: s.entries.iter().collect(),
            })
            .collect()
    }
}

/// The fingerprints of a session, and its patch when it differs from `prev`.
fn patch<'a>(
    c: Changed<'a>,
    prev: Option<&Arc<SessionPrint>>,
) -> Result<(SessionPrint, Option<PatchRef<'a>>)> {
    let Changed { id: _, mut meta, prints, at, entries } = c;
    let research = meta.research.take();
    let len = prints.len();
    let print = SessionPrint {
        meta: blake3::hash(&serde_json::to_vec(&meta)?),
        research: blake3::hash(&serde_json::to_vec(&research)?),
        entries: prints,
    };
    let keep_research = prev.is_some_and(|p| p.research == print.research);
    let same_meta = prev.is_some_and(|p| p.meta == print.meta && p.entries.len() == len);
    if keep_research && same_meta && at.is_empty() {
        return Ok((print, None));
    }
    if !keep_research {
        meta.research = research;
    }
    Ok((print, Some(PatchRef { meta, keep_research, len, at, entries })))
}

/// Fingerprints freshly read sessions, before anything touches them.
pub(super) fn on_disk(sessions: &[Session], file: BaseFile) -> OnDisk {
    let all: Vec<&Session> = sessions.iter().collect();
    let prints = changed(&all, &OnDisk::default())
        .into_iter()
        .map(|c| Ok((c.id.to_string(), Arc::new(patch(c, None)?.0))))
        .collect::<Result<BTreeMap<_, _>>>();
    match prints {
        // Ambiguous ids cannot be told apart in a journal.
        Ok(prints) if prints.len() == sessions.len() => OnDisk {
            sessions: prints,
            order: sessions.iter().map(|s| s.id.clone()).collect(),
            file: Some(file),
        },
        _ => OnDisk::default(),
    }
}

/// Counts and hashes what goes into the base, so its journal can name it.
struct HashingWriter<W> {
    inner: W,
    hasher: blake3::Hasher,
    len: u64,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.len += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Atomically rewrites `sessions.json` with all of `sessions`, then drops the journal it replaces.
pub(super) fn write_base(path: &Path, sessions: &[impl Serialize]) -> Result<BaseFile> {
    let mut id = None;
    atomic_write_with(path, |f| {
        let out = HashingWriter { inner: f, hasher: blake3::Hasher::new(), len: 0 };
        let mut w = BufWriter::with_capacity(WRITE_BUF_CAPACITY, out);
        serde_json::to_writer(&mut w, &SessionsFileRef { sessions })?;
        w.flush()?;
        id = Some((w.get_ref().len, w.get_ref().hasher.finalize()));
        Ok(())
    })?;
    let (len, hash) = id.expect("written above");
    // Left behind it is harmless: it names the old base, and the next append starts it over.
    let _ = fs::remove_file(journal_path(path));
    Ok(BaseFile::new(len, hash, fs::metadata(path).and_then(|m| m.modified()).ok()))
}

/// Adds `record` to `buf` behind its length and checksum.
fn encode(mut buf: Vec<u8>, record: &RecordRef<'_>) -> Result<Vec<u8>> {
    let frame = buf.len();
    buf.resize(frame + FRAME_LEN, 0);
    serde_json::to_writer(&mut buf, record)?;
    let (head, payload) = buf.split_at_mut(frame + FRAME_LEN);
    head[frame..frame + 8].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    head[frame + 8..].copy_from_slice(blake3::hash(payload).as_bytes());
    Ok(buf)
}

/// Appends one record and returns the new journal length. The file is first cut back to
/// `journal_len`, so what a failed append left behind can never sit under a later record.
fn append(path: &Path, file: &BaseFile, record: &RecordRef<'_>) -> Result<u64> {
    let fresh = file.journal_len == 0;
    let buf = encode(if fresh { file.header().to_vec() } else { Vec::new() }, record)?;
    let journal = journal_path(path);
    let mut f = retry_transient(|| {
        fs::OpenOptions::new().write(true).create(fresh).truncate(fresh).open(&journal)
    })?;
    if f.metadata()?.len() < file.journal_len {
        anyhow::bail!("sessions.journal is shorter than what was written to it");
    }
    let mut write = || {
        f.set_len(file.journal_len)?;
        std::io::Seek::seek(&mut f, std::io::SeekFrom::End(0))?;
        f.write_all(&buf)?;
        #[cfg(test)]
        bench::slow_disk(buf.len() as u64);
        f.sync_data()
    };
    if let Err(e) = write() {
        let _ = f.set_len(file.journal_len);
        return Err(e.into());
    }
    Ok(file.journal_len + buf.len() as u64)
}

pub(super) struct Replayed {
    pub(super) sessions: Vec<Session>,
    /// Bytes of the journal that were applied, header included.
    pub(super) good_len: u64,
    /// The journal goes on after `good_len` with something other than a cut-off last write.
    pub(super) bad: bool,
    /// The session order of the last record, empty without one.
    order: Vec<String>,
    /// Patches for sessions the base does not have (they could not be read there).
    pub(super) skipped: usize,
}

pub(super) fn names_base(journal: &[u8], file: &BaseFile) -> bool {
    journal.starts_with(&file.header())
}

pub(super) fn has_records(journal: &[u8]) -> bool {
    journal.len() > HEADER_LEN
}

/// The next whole record at the start of `rest`, with its full length.
fn next_record<T: serde::de::DeserializeOwned>(rest: &[u8]) -> Option<(T, usize)> {
    let len = usize::try_from(u64::from_le_bytes(rest.get(..8)?.try_into().ok()?)).ok()?;
    let end = FRAME_LEN.checked_add(len)?;
    let payload = rest.get(FRAME_LEN..end)?;
    if blake3::hash(payload).as_bytes()[..] != rest[8..FRAME_LEN] {
        return None;
    }
    Some((serde_json::from_slice(payload).ok()?, end))
}

/// A write that never finished: it runs past the end of the file, or the disk only got as far as
/// making the file longer.
fn is_torn(rest: &[u8]) -> bool {
    let len = rest.get(..8).map(|b| u64::from_le_bytes(b.try_into().expect("8 bytes")));
    len.is_none_or(|len| len > rest.len().saturating_sub(FRAME_LEN) as u64)
        || rest.iter().all(|&b| b == 0)
}

/// Applies the records of a journal that [`names_base`].
pub(super) fn replay(base: Vec<Session>, journal: &[u8]) -> Replayed {
    let mut good = HEADER_LEN;
    let Some((first, end)) = next_record::<Record>(&journal[good..]) else {
        let rest = &journal[good..];
        let bad = !rest.is_empty() && !is_torn(rest);
        return Replayed { sessions: base, good_len: good as u64, bad, order: Vec::new(), skipped: 0 };
    };
    let mut skipped = 0;
    let mut map: HashMap<String, Session> = base.into_iter().map(|s| (s.id.clone(), s)).collect();
    let mut next = Some((first, end));
    let mut order = Vec::new();
    while let Some((record, len)) = next {
        good += len;
        order = record.order;
        for patch in record.sessions {
            if !apply(&mut map, patch) {
                skipped += 1;
            }
        }
        if map.len() > order.len() {
            let keep: HashSet<&str> = order.iter().map(String::as_str).collect();
            map.retain(|id, _| keep.contains(id.as_str()));
        }
        next = next_record(&journal[good..]);
    }
    let rest = &journal[good..];
    Replayed {
        sessions: order.iter().filter_map(|id| map.remove(id)).collect(),
        good_len: good as u64,
        bad: !rest.is_empty() && !is_torn(rest),
        order,
        skipped,
    }
}

/// False, with the session left as it was, when the patch needs entries that are not there.
fn apply(map: &mut HashMap<String, Session>, patch: Patch) -> bool {
    let Patch { mut meta, keep_research, len, at, entries } = patch;
    let old = map.get(&meta.id);
    let have = old.map_or(0, |s| s.entries.len()).min(len);
    let new: Vec<usize> = at.iter().copied().filter(|&i| i >= have).collect();
    if at.len() != entries.len() || !new.iter().copied().eq(have..len) || (keep_research && old.is_none()) {
        return false;
    }
    if let Some(old) = map.remove(&meta.id) {
        meta.entries = old.entries;
        if keep_research {
            meta.research = old.research;
        }
    }
    meta.entries.truncate(len);
    for (i, e) in at.into_iter().zip(entries) {
        match meta.entries.get_mut(i) {
            Some(slot) => *slot = e,
            None => meta.entries.push(e),
        }
    }
    map.insert(meta.id.clone(), meta);
    true
}

/// Folds the journal into the base. It works from the files, so nobody has to keep or clone the
/// whole history for it, and only the sessions in the journal are parsed: the rest is copied as
/// text. `Ok(None)`: the files are not what this process wrote, the base must be rewritten from
/// memory.
pub(super) fn compact(path: &Path, file: &BaseFile) -> Result<Option<BaseFile>> {
    let raw = fs::read(path)?;
    let journal = fs::read(journal_path(path))?;
    if raw.len() as u64 != file.len || blake3::hash(&raw) != file.hash || !names_base(&journal, file) {
        return Ok(None);
    }
    let mut touched = HashSet::new();
    let mut rest = &journal[HEADER_LEN..];
    while let Some((record, len)) = next_record::<RecordIds>(rest) {
        touched.extend(record.sessions.into_iter().map(|p| p.meta.id));
        rest = &rest[len..];
    }
    let mut kept = HashMap::new();
    let mut parsed = Vec::new();
    for text in serde_json::from_slice::<RawFile>(&raw)?.sessions {
        let Head { id } = serde_json::from_str(text.get())?;
        if touched.contains(&id) {
            parsed.push(serde_json::from_str(text.get())?);
        } else {
            kept.insert(id, text);
        }
    }
    let r = replay(parsed, &journal);
    if r.good_len != file.journal_len || r.skipped > 0 {
        return Ok(None);
    }
    drop(journal);
    let mut changed: HashMap<String, Session> = r.sessions.into_iter().map(|s| (s.id.clone(), s)).collect();
    let all: Option<Vec<Folded<'_>>> = r
        .order
        .iter()
        .map(|id| match changed.remove(id) {
            Some(s) => Some(Folded::Changed(Box::new(s))),
            None => kept.get(id).copied().map(Folded::Kept),
        })
        .collect();
    all.map(|all| write_base(path, &all)).transpose()
}

/// Brings the files from `prev` to `order`, where `dirty` are the sessions that may have changed
/// and every other one is as in `prev`. With `all` the base can be written when the journal will
/// not do, and `rewrite` puts everything there anyway. Returns what is on disk now.
pub(super) fn save(
    path: &Path,
    prev: &OnDisk,
    order: &[String],
    dirty: Vec<Changed<'_>>,
    all: Option<&[&Session]>,
    rewrite: bool,
) -> Result<OnDisk> {
    let mut dirty: HashMap<&str, Changed<'_>> = dirty.into_iter().map(|c| (c.id, c)).collect();
    let mut sessions = BTreeMap::new();
    let mut patches = Vec::new();
    for id in order {
        let old = prev.sessions.get(id);
        let print = match (dirty.remove(id.as_str()), old) {
            (Some(c), _) => {
                let (print, patch) = patch(c, old)?;
                patches.extend(patch);
                Arc::new(print)
            }
            (None, Some(old)) => old.clone(),
            (None, None) => anyhow::bail!("delta save cache miss for session {id}"),
        };
        sessions.insert(id.clone(), print);
    }

    let file = prev.file.as_ref().filter(|f| f.untouched(path));
    let saved = match file {
        Some(f) if patches.is_empty() && order == prev.order && !(rewrite && f.journal_len > 0) => {
            Ok(f.clone())
        }
        Some(f) if !rewrite => append(path, f, &RecordRef { order, sessions: patches }).map(|len| {
            BaseFile { journal_len: len, ..f.clone() }
        }),
        _ => Err(anyhow::anyhow!("sessions.json changed on disk")),
    };
    let mut file = match saved {
        Ok(f) => Some(f),
        Err(e) => match all {
            Some(all) => Some(write_base(path, all)?),
            None => return Err(e),
        },
    };
    if let Some(f) = file.as_mut().filter(|f| f.journal_len > f.compact_at) {
        match compact(path, f) {
            Ok(new) => file = new,
            // The save itself is done. Try again when the journal has grown a good bit more.
            Err(_) => f.compact_at = f.journal_len * 2,
        }
    }
    Ok(OnDisk { sessions, order: order.to_vec(), file })
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{self, blank, corrupt_files, disk_bytes, temp_dir};
    use super::*;

    /// The changed entry indexes of the first session in every record.
    pub(in crate::storage) fn records(path: &Path) -> Vec<Vec<usize>> {
        let journal = fs::read(journal_path(path)).unwrap();
        let mut rest = &journal[HEADER_LEN..];
        let mut out = Vec::new();
        while let Some((r, len)) = next_record::<Record>(rest) {
            out.push(r.sessions.into_iter().next().map(|p| p.at).unwrap_or_default());
            rest = &rest[len..];
        }
        out
    }

    /// CPU part of one save, without the disk.
    pub(in crate::storage) fn encode_only(snap: &Snapshot) -> usize {
        let sessions = snap
            .changed()
            .into_iter()
            .filter_map(|c| {
                let old = snap.base.sessions.get(c.id);
                patch(c, old).unwrap().1
            })
            .collect();
        encode(Vec::new(), &RecordRef { order: &snap.order, sessions }).unwrap().len()
    }

    /// One mu run: its files, its generation and what it knows.
    struct Run {
        dir: PathBuf,
        path: PathBuf,
        last: Mutex<u64>,
        cache: SessionCache,
    }

    impl Run {
        fn new() -> Self {
            let dir = temp_dir();
            let path = dir.join("sessions.json");
            Self { dir, path, last: Mutex::new(0), cache: Default::default() }
        }

        /// Starts over from the files, like a new process.
        fn restart(&mut self) -> LoadedSessions {
            let (loaded, on_disk) = load_sessions_with_state(&self.path);
            self.last = Mutex::new(0);
            self.cache = Mutex::new(Arc::new(on_disk));
            loaded
        }

        fn full(&self, sessions: &[Session]) -> Result<bool> {
            let next = *self.last.lock().unwrap() + 1;
            save_sessions_full_to(&self.path, sessions, next, &self.last, Some(&self.cache))
        }

        fn quit(&self, sessions: &[Session]) -> Result<bool> {
            let next = *self.last.lock().unwrap() + 1;
            save_sessions_all_to(&self.path, sessions, next, &self.last, &self.cache, true)
        }

        /// Like `flush_persist_sessions`: a full copy only when the files are not known.
        fn delta(&self, sessions: &[Session], dirty: usize) -> Result<bool> {
            let order: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
            let next = *self.last.lock().unwrap() + 1;
            match snapshot_changes_of(&self.cache, order, &[&sessions[dirty]]) {
                Some(snap) => save_sessions_changes_to(&self.path, &snap, next, &self.last, &self.cache),
                None => self.full(sessions),
            }
        }

        fn journal(&self) -> PathBuf {
            journal_path(&self.path)
        }

        fn base(&self) -> Vec<u8> {
            fs::read(&self.path).unwrap()
        }

        /// Makes the next save fold the journal in.
        fn compact_next(&self) {
            let mut cache = self.cache.lock().unwrap();
            let mut file = cache.file.clone().unwrap();
            file.compact_at = 0;
            *cache = Arc::new(OnDisk {
                sessions: cache.sessions.clone(),
                order: cache.order.clone(),
                file: Some(file),
            });
        }
    }

    impl Drop for Run {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn json(sessions: &[Session]) -> Vec<u8> {
        serde_json::to_vec(&SessionsFileRef { sessions: &sessions.iter().collect::<Vec<_>>() }).unwrap()
    }

    /// One that loads exactly as it was saved.
    fn rich_session(title: &str) -> Session {
        let mut s = vec![tests::rich_session(title)];
        normalize_loaded(&mut s);
        s.remove(0)
    }

    fn note(text: &str) -> FlightEntry {
        FlightEntry::SystemNote { text: text.into(), is_error: false }
    }

    fn stale_files(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".stale-"))
            .count()
    }

    #[test]
    fn journal_round_trips_added_deleted_reordered_and_rewound_sessions() {
        let mut run = Run::new();
        let mut s = vec![rich_session("a"), rich_session("b"), blank("c")];
        run.full(&s).unwrap();
        let base = run.base();

        s[0].entries.push(note("one"));
        run.delta(&s, 0).unwrap();
        s[1].entries.truncate(1); // rewind
        s[1].pinned = true;
        run.delta(&s, 1).unwrap();
        s.insert(0, rich_session("new"));
        run.delta(&s, 0).unwrap();
        let gone = s.remove(3);
        s.swap(0, 2);
        run.full(&s).unwrap();
        // Deleted and brought back: all of it is written again.
        s.push(gone);
        run.full(&s).unwrap();

        assert_eq!(run.base(), base, "only the journal grew");
        assert_eq!(records(&run.path).len(), 5);
        assert_eq!(disk_bytes(&run.path), json(&s));
        let loaded = run.restart();
        assert!(loaded.notice.is_none() && !loaded.save_blocked);
        assert_eq!(json(&loaded.sessions), json(&s));
    }

    #[test]
    fn first_save_after_a_restart_appends_and_quit_leaves_all_in_the_base() {
        let mut run = Run::new();
        let mut s = vec![rich_session("a"), rich_session("b")];
        run.full(&s).unwrap();
        s[0].title = "a2".into();
        run.delta(&s, 0).unwrap();
        let base = run.base();

        run.restart();
        s[1].entries.push(note("after restart"));
        run.delta(&s, 1).unwrap();
        assert_eq!(run.base(), base);
        assert_eq!(records(&run.path).len(), 2);
        assert_eq!(disk_bytes(&run.path), json(&s));

        run.quit(&s).unwrap();
        assert_eq!(run.base(), json(&s));
        assert!(!run.journal().exists());
        // Nothing left to write: the base is not touched again.
        let written = fs::metadata(&run.path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        run.quit(&s).unwrap();
        assert_eq!(fs::metadata(&run.path).unwrap().modified().unwrap(), written);
    }

    #[test]
    fn a_run_that_died_keeps_what_the_files_said_apart_from_what_loading_made_of_it() {
        let mut run = Run::new();
        let mut s = vec![rich_session("a"), blank("b")];
        s[0].status = SessionStatus::Running;
        run.full(&s).unwrap();
        // Loading settles the running session and adds a note, but only in memory so far.
        let mut live = run.restart().sessions;
        assert_eq!(live[0].entries.len(), s[0].entries.len() + 1);
        live[1].title = "b2".into();
        run.delta(&live, 1).unwrap();
        // Died again before that session was ever saved: one note, not two.
        assert_eq!(json(&run.restart().sessions), json(&live));
        live[0].entries.push(note("next"));
        run.delta(&live, 0).unwrap();
        assert_eq!(json(&run.restart().sessions), json(&live));
    }

    #[test]
    fn a_torn_last_record_is_dropped_at_every_byte() {
        let mut run = Run::new();
        let mut s = vec![blank("a"), blank("b")];
        s.iter_mut().for_each(|s| s.nodes.clear()); // keeps the record short
        run.full(&s).unwrap();
        let empty = s.clone();
        s[0].entries.push(note("kept"));
        run.delta(&s, 0).unwrap();
        let kept = json(&s);
        let good = fs::read(run.journal()).unwrap().len();
        s[1].entries.push(note("torn"));
        run.delta(&s, 1).unwrap();
        let whole = fs::read(run.journal()).unwrap();

        // In memory at every byte of both records.
        for cut in HEADER_LEN..whole.len() {
            let r = replay(empty.clone(), &whole[..cut]);
            let (len, state) = if cut < good { (HEADER_LEN, json(&empty)) } else { (good, kept.clone()) };
            assert_eq!(r.good_len, len as u64, "cut at {cut}");
            assert!(!r.bad && r.skipped == 0, "cut at {cut}");
            assert_eq!(json(&r.sessions), state, "cut at {cut}");
        }
        // Through the files at some of them, the header and the ends included.
        let some = [0, 1, HEADER_LEN - 1, HEADER_LEN, HEADER_LEN + 1, good - 1, good, good + 1, whole.len() - 1];
        for cut in some.into_iter().chain((0..whole.len()).step_by(97)) {
            fs::write(run.journal(), &whole[..cut]).unwrap();
            let loaded = run.restart();
            assert!(loaded.notice.is_none() && !loaded.save_blocked, "cut at {cut}");
            assert_eq!(json(&loaded.sessions), if cut < good { json(&empty) } else { kept.clone() }, "cut at {cut}");
            // The next save starts where the good part ended.
            run.full(&s).unwrap();
            assert_eq!(disk_bytes(&run.path), json(&s), "cut at {cut}");
            if cut >= good {
                assert_eq!(fs::read(run.journal()).unwrap().len(), whole.len(), "cut at {cut}");
            }
        }
        // The file got longer but the data never arrived.
        let mut zeros = whole[..good].to_vec();
        zeros.resize(whole.len(), 0);
        fs::write(run.journal(), zeros).unwrap();
        let loaded = run.restart();
        assert!(loaded.notice.is_none());
        assert_eq!(json(&loaded.sessions), kept);
        assert!(corrupt_files(&run.dir).is_empty());
    }

    #[test]
    fn a_bad_record_in_the_middle_stops_the_replay_and_is_backed_up() {
        let mut run = Run::new();
        let mut s = vec![blank("a")];
        run.full(&s).unwrap();
        let mut ends = Vec::new();
        let mut states = Vec::new();
        for i in 0..3 {
            s[0].entries.push(note(&format!("n{i}")));
            run.delta(&s, 0).unwrap();
            ends.push(fs::metadata(run.journal()).unwrap().len() as usize);
            states.push(json(&s));
        }
        let mut bytes = fs::read(run.journal()).unwrap();
        bytes[ends[0] + FRAME_LEN + 5] ^= 1;
        fs::write(run.journal(), &bytes).unwrap();

        let loaded = run.restart();
        assert_eq!(json(&loaded.sessions), states[0]);
        assert!(!loaded.save_blocked);
        assert!(loaded.notice.unwrap().contains("sessions.journal saved to"));
        let backups = corrupt_files(&run.dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(&backups[0]).unwrap(), bytes);
        run.delta(&s, 0).unwrap();
        assert_eq!(disk_bytes(&run.path), json(&s));
    }

    #[test]
    fn a_journal_of_another_base_is_never_applied() {
        let mut run = Run::new();
        let mut s = vec![blank("a")];
        run.full(&s).unwrap();
        s[0].title = "from the journal".into();
        run.delta(&s, 0).unwrap();
        // An older mu or a hand edit replaced the base after a crash.
        s[0].title = "edited".into();
        fs::write(&run.path, json(&s)).unwrap();

        let loaded = run.restart();
        assert_eq!(loaded.sessions[0].title, "edited");
        assert!(loaded.notice.is_none() && !loaded.save_blocked);
        assert!(!run.journal().exists());
        assert_eq!(stale_files(&run.dir), 1, "kept, because it can hold the only copy");
        s[0].title = "goes on".into();
        run.delta(&s, 0).unwrap();
        assert_eq!(json(&run.restart().sessions), json(&s));
    }

    #[test]
    fn dying_between_the_new_base_and_the_journal_reset_loses_nothing() {
        let mut run = Run::new();
        let mut s = vec![rich_session("a")];
        run.full(&s).unwrap();
        s[0].entries.push(note("one"));
        run.delta(&s, 0).unwrap();
        let old_journal = fs::read(run.journal()).unwrap();
        run.compact_next();
        s[0].entries.push(note("two"));
        run.delta(&s, 0).unwrap();
        assert!(!run.journal().exists());
        // The reset never happened.
        fs::write(run.journal(), &old_journal).unwrap();
        // This run goes on: its next append starts the journal over.
        s[0].entries.push(note("three"));
        run.delta(&s, 0).unwrap();
        assert_eq!(disk_bytes(&run.path), json(&s));
        // And a new run ignores the old one.
        run.quit(&s).unwrap();
        fs::write(run.journal(), &old_journal).unwrap();
        assert_eq!(json(&run.restart().sessions), json(&s));
    }

    #[test]
    fn a_large_journal_is_folded_into_the_base() {
        let mut run = Run::new();
        let mut s = vec![rich_session("a"), blank("b")];
        run.full(&s).unwrap();
        s[0].entries.push(note("one"));
        run.delta(&s, 0).unwrap();
        run.compact_next();
        s[1].title = "b2".into();
        run.delta(&s, 1).unwrap();
        assert_eq!(run.base(), json(&s));
        assert!(!run.journal().exists());
        s[1].title = "b3".into();
        run.delta(&s, 1).unwrap();
        assert_eq!(records(&run.path).len(), 1);
        assert_eq!(json(&run.restart().sessions), json(&s));

        // By size: one record over the limit.
        let before = run.base();
        s[0].entries.push(note(&"x".repeat(COMPACT_MIN as usize)));
        run.delta(&s, 0).unwrap();
        assert_ne!(run.base(), before);
        assert_eq!(run.base(), json(&s));
        assert!(!run.journal().exists());
    }

    #[test]
    fn quitting_while_a_fold_runs_loses_nothing_and_the_ui_thread_goes_on() {
        let mut run = Run::new();
        let mut s = vec![rich_session("a"), rich_session("b")];
        run.full(&s).unwrap();
        s[0].entries.push(note("one"));
        run.delta(&s, 0).unwrap();
        run.compact_next();
        s[0].entries.push(note("folded in"));
        let folding = s.clone();
        let mut order: Vec<String> = s.iter().map(|s| s.id.clone()).collect();
        std::thread::scope(|scope| {
            let (run, folding) = (&run, &folding);
            let fold = scope.spawn(move || {
                bench::SLOW_DISK.set(Some((1 << 40, 500)));
                run.delta(folding, 0)
            });
            let tmp = run.path.with_file_name("sessions.json.tmp");
            while !tmp.exists() {
                assert!(!fold.is_finished(), "it never folded");
                std::thread::sleep(Duration::from_millis(1));
            }
            s[1].entries.push(note("typed during the fold"));
            // What the UI thread does for the next save does not wait for the fold.
            assert!(delta_possible_in(&run.cache.lock().unwrap(), &order, &HashSet::new()));
            assert!(snapshot_changes_of(&run.cache, std::mem::take(&mut order), &[&s[1]]).is_some());
            assert!(tmp.exists() && !fold.is_finished());
            // Like `save_sessions`: a newer generation, taken while the older save still runs.
            assert!(save_sessions_all_to(&run.path, &s, 9, &run.last, &run.cache, true).unwrap());
            assert!(fold.join().unwrap().unwrap());
        });
        assert_eq!(run.base(), json(&s));
        assert!(!run.journal().exists());
        assert_eq!(json(&run.restart().sessions), json(&s));
        // A save that was queued before the quit comes too late to undo it.
        assert!(!save_sessions_full_to(&run.path, &folding, 0, &run.last, Some(&run.cache)).unwrap());
        assert_eq!(run.base(), json(&s));
    }

    #[test]
    fn a_fold_copies_sessions_it_has_no_changes_for() {
        let run = Run::new();
        let mut s = vec![rich_session("a"), rich_session("b"), rich_session("c")];
        // Not how mu writes it, so the copy can be told from a rewrite.
        let spaced = serde_json::to_string_pretty(&s[1]).unwrap();
        let [a, c] = [0, 2].map(|i| serde_json::to_string(&s[i]).unwrap());
        fs::write(&run.path, format!("{{\"sessions\":[{a},{spaced},{c}]}}")).unwrap();
        *run.cache.lock().unwrap() = Arc::new(load_sessions_with_state(&run.path).1);
        run.compact_next();
        s[2].title = "c2".into();
        s.swap(0, 2);
        run.full(&s).unwrap();
        assert!(!run.journal().exists());
        assert!(String::from_utf8(run.base()).unwrap().contains(&spaced));
        assert_eq!(disk_bytes(&run.path), json(&s));
    }

    /// Suggesting, starting and dismissing tasks, and opening, folding and removing sessions.
    #[test]
    fn child_sessions_and_suggested_tasks_load_like_a_full_save() {
        let mut run = Run::new();
        let task = |id: &str| crate::model::SideTask {
            id: id.into(),
            title: format!("Task {id}"),
            why: "because".into(),
            prompt: "do it".into(),
        };
        let mut s = vec![rich_session("root"), blank("other")];
        run.full(&s).unwrap();
        let base = run.base();
        let mut saves = 0;
        let mut check = |run: &mut Run, s: &[Session], dirty: Option<usize>| {
            match dirty {
                Some(i) => run.delta(s, i).unwrap(),
                None => run.full(s).unwrap(),
            };
            saves += 1;
            assert_eq!(records(&run.path).len(), saves, "every step is worth a record");
            let loaded = run.restart();
            assert!(loaded.notice.is_none() && !loaded.save_blocked);
            assert_eq!(json(&loaded.sessions), json(s));
        };
        for id in ["1", "2", "3"] {
            s[0].side_tasks.push(task(id));
            check(&mut run, &s, Some(0));
        }
        // Started: the task leaves its session and a child takes the first place.
        for id in ["1", "2"] {
            let root = s.iter().position(|s| s.title == "root").unwrap();
            s[root].side_tasks.retain(|t| t.id != id);
            s[root].children_folded = false;
            let mut child = blank(id);
            child.parent_id = Some(s[root].id.clone());
            child.entries.push(note("do it"));
            s.insert(0, child);
            check(&mut run, &s, None);
        }
        s[2].children_folded = true;
        check(&mut run, &s, Some(2));
        s[2].side_tasks.clear(); // dismissed
        check(&mut run, &s, Some(2));
        s[0].entries.push(note("the child goes on"));
        check(&mut run, &s, Some(0));
        s.remove(1); // one child removed
        check(&mut run, &s, None);
        s.remove(1); // the root removed: its last child stands alone
        s[0].parent_id = None;
        check(&mut run, &s, None);
        assert_eq!(run.base(), base, "all of it is in the journal");
        run.quit(&s).unwrap();
        assert_eq!(run.base(), json(&s));
    }

    #[test]
    fn compaction_never_folds_in_files_it_did_not_write() {
        let run = Run::new();
        let mut s = vec![blank("a"), blank("b")];
        run.full(&s).unwrap();
        s[0].title = "a2".into();
        run.delta(&s, 0).unwrap();
        // Damage an old record behind mu's back.
        let mut bytes = fs::read(run.journal()).unwrap();
        bytes[HEADER_LEN + FRAME_LEN + 5] ^= 1;
        fs::write(run.journal(), bytes).unwrap();
        run.compact_next();
        s[1].title = "b2".into();
        run.delta(&s, 1).unwrap();
        // The next flush has to be a full one, which puts it right from memory.
        let order: Vec<String> = s.iter().map(|s| s.id.clone()).collect();
        assert!(!delta_possible_in(&run.cache.lock().unwrap(), &order, &HashSet::new()));
        run.full(&s).unwrap();
        assert_eq!(run.base(), json(&s));
    }

    #[test]
    fn a_failed_append_changes_nothing_and_a_full_save_gets_through() {
        let mut run = Run::new();
        let mut s = vec![blank("a"), blank("b")];
        run.full(&s).unwrap();
        s[0].title = "a2".into();
        run.delta(&s, 0).unwrap();
        let read_only = |on| {
            let mut p = fs::metadata(run.journal()).unwrap().permissions();
            p.set_readonly(on);
            fs::set_permissions(run.journal(), p).unwrap();
        };

        // Half a record left behind by a failed write is cut off by the next one.
        let mut bytes = fs::read(run.journal()).unwrap();
        bytes.extend_from_slice(&[7; 500]);
        fs::write(run.journal(), bytes).unwrap();
        s[1].title = "b2".into();
        run.delta(&s, 1).unwrap();
        assert_eq!(disk_bytes(&run.path), json(&s));
        assert_eq!(records(&run.path).len(), 2);

        read_only(true);
        let base = run.base();
        s[1].title = "b3".into();
        assert!(run.delta(&s, 1).is_err());
        assert_eq!(*run.last.lock().unwrap(), 3);
        assert_eq!(run.base(), base);
        // The retry copies everything and does without the journal.
        run.delta(&s, 1).unwrap();
        assert_eq!(run.base(), json(&s));
        if run.journal().exists() {
            read_only(false);
        }
        s[1].title = "b4".into();
        run.delta(&s, 1).unwrap();
        assert_eq!(records(&run.path).len(), 1);

        // A full save with everything at hand gets through at once.
        read_only(true);
        s[0].title = "a3".into();
        run.full(&s).unwrap();
        assert_eq!(run.base(), json(&s));
        if run.journal().exists() {
            read_only(false);
        }
        assert_eq!(json(&run.restart().sessions), json(&s));
    }

    #[test]
    fn a_snapshot_of_an_older_state_is_refused() {
        let run = Run::new();
        let mut s = vec![blank("a"), blank("b")];
        run.full(&s).unwrap();
        s[0].title = "a2".into();
        let order: Vec<String> = s.iter().map(|s| s.id.clone()).collect();
        let snap = snapshot_changes_of(&run.cache, order, &[&s[0]]).unwrap();
        s[1].title = "b2".into();
        run.delta(&s, 1).unwrap();
        assert!(save_sessions_changes_to(&run.path, &snap, 9, &run.last, &run.cache).is_err());
        run.delta(&s, 0).unwrap();
        assert_eq!(disk_bytes(&run.path), json(&s));
    }

    #[test]
    fn a_base_replaced_while_running_is_not_appended_to() {
        let run = Run::new();
        let mut s = vec![blank("a"), blank("b")];
        run.full(&s).unwrap();
        fs::write(&run.path, b"{\"sessions\":[]}").unwrap();
        s[0].title = "a2".into();
        assert!(run.delta(&s, 0).is_err(), "b is not at hand");
        run.delta(&s, 0).unwrap();
        assert_eq!(run.base(), json(&s));
    }

    #[test]
    fn a_corrupt_base_keeps_the_journal_as_a_backup() {
        for raw in [&b"{ nope"[..], br#"{"sessions":[{"broken":true}]}"#] {
            let mut run = Run::new();
            let mut s = vec![blank("a")];
            run.full(&s).unwrap();
            s[0].title = "a2".into();
            run.delta(&s, 0).unwrap();
            let journal = fs::read(run.journal()).unwrap();
            fs::write(&run.path, raw).unwrap();

            let loaded = run.restart();
            assert!(loaded.sessions.is_empty() && !loaded.save_blocked);
            assert!(loaded.notice.unwrap().contains("sessions.journal saved to"));
            let backups = corrupt_files(&run.dir);
            assert_eq!(backups.len(), 2);
            assert!(backups.iter().any(|b| fs::read(b).unwrap() == journal));
            assert!(backups.iter().any(|b| fs::read(b).unwrap() == raw));
            run.full(&s).unwrap();
            assert_eq!(run.base(), json(&s));
        }
    }

    #[test]
    fn an_unreadable_journal_blocks_saving() {
        let mut run = Run::new();
        let s = vec![blank("a")];
        run.full(&s).unwrap();
        fs::create_dir(run.journal()).unwrap();
        let loaded = run.restart();
        assert!(loaded.save_blocked);
        assert!(loaded.notice.unwrap().contains("Could not read sessions.journal"));
        assert_eq!(loaded.sessions.len(), 1);
    }

    #[test]
    fn a_missing_base_does_not_bring_the_journal_back() {
        let mut run = Run::new();
        let mut s = vec![blank("a")];
        run.full(&s).unwrap();
        s[0].title = "a2".into();
        run.delta(&s, 0).unwrap();
        fs::remove_file(&run.path).unwrap();
        assert!(run.restart().sessions.is_empty());
        assert_eq!(stale_files(&run.dir), 1);
    }

    #[test]
    fn unchanged_research_is_not_written_again() {
        let mut run = Run::new();
        let mut s = vec![blank("a")];
        s[0].research = Some(crate::model::ResearchState::new("long ".repeat(20_000)));
        run.full(&s).unwrap();
        s[0].title = "a2".into();
        run.delta(&s, 0).unwrap();
        assert!(fs::metadata(run.journal()).unwrap().len() < 20_000);
        assert_eq!(disk_bytes(&run.path), json(&s));
        s[0].research = None;
        run.delta(&s, 0).unwrap();
        assert_eq!(disk_bytes(&run.path), json(&s));
        assert!(run.restart().sessions[0].research.is_none());
    }

    /// Any order of edits, saves, restarts and compactions loads like a full save of the same state.
    #[test]
    fn random_edits_load_like_a_full_save() {
        for seed in 1..=5u64 {
            let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut rnd = |n: usize| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % n.max(1) as u64) as usize
            };
            let mut run = Run::new();
            let mut s = vec![rich_session("a"), rich_session("b"), blank("c")];
            run.full(&s).unwrap();
            for step in 0..120 {
                let i = rnd(s.len());
                let n = s[i].entries.len();
                let mut everything = false;
                match rnd(14) {
                    0 => s[i].title = format!("t{step}"),
                    1 | 2 => s[i].entries.push(note(&format!("e{step}"))),
                    3 => s[i].entries.truncate(rnd(n + 1)),
                    4 if n > 0 => s[i].entries[rnd(n)] = note(&format!("changed {step}")),
                    5 if n > 0 => drop(s[i].entries.remove(rnd(n))),
                    6 => s[i].entries.insert(rnd(n + 1), note(&format!("inserted {step}"))),
                    7 => {
                        s.insert(i, rich_session(&format!("new {step}")));
                    }
                    8 => s[i].children_folded = !s[i].children_folded,
                    9 => s[i].side_tasks.push(crate::model::SideTask {
                        id: format!("task {step}"),
                        title: "T".into(),
                        why: "W".into(),
                        prompt: "P".into(),
                    }),
                    10 => drop(s[i].side_tasks.pop()),
                    11 => {
                        let mut child = blank(&format!("child {step}"));
                        child.parent_id = Some(s[i].id.clone());
                        s.insert(0, child);
                        everything = true;
                    }
                    12 if s.len() > 1 => {
                        let gone = s.remove(i).id;
                        for s in s.iter_mut().filter(|s| s.parent_id.as_ref() == Some(&gone)) {
                            s.parent_id = None;
                        }
                        everything = true;
                    }
                    _ => {
                        let j = rnd(s.len());
                        s.swap(i, j);
                        everything = true;
                    }
                }
                match rnd(20) {
                    0 => run.compact_next(),
                    1 => drop(run.quit(&s).unwrap()),
                    _ => {}
                }
                if everything || rnd(4) == 0 {
                    run.full(&s).unwrap();
                } else {
                    run.delta(&s, i).unwrap();
                }
                assert_eq!(disk_bytes(&run.path), json(&s), "seed {seed} step {step}");
                if rnd(10) == 0 {
                    let loaded = run.restart();
                    assert!(loaded.notice.is_none() && !loaded.save_blocked);
                    assert_eq!(json(&loaded.sessions), json(&s), "seed {seed} step {step}");
                }
            }
        }
    }
}
