use calamus_tree::{Key, Value};
use calamus_types::Generation;
use std::{collections::{BTreeMap, BTreeSet, VecDeque}, ops::Bound, sync::Arc};

const FEED_CAPACITY: usize = 256;
const FEED_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct KeyRange {
    pub lower: Option<Key>,
    pub upper: Option<Key>,
}

impl KeyRange {
    pub fn bounds(&self) -> (Bound<&[u8]>, Bound<&[u8]>) {
        (self.lower.as_deref().map_or(Bound::Unbounded, Bound::Included),
         self.upper.as_deref().map_or(Bound::Unbounded, Bound::Excluded))
    }
    fn contains(&self, key: &[u8]) -> bool {
        self.lower.as_deref().is_none_or(|lo| key >= lo)
            && self.upper.as_deref().is_none_or(|hi| key < hi)
    }
}

#[derive(Clone, Default)]
pub(crate) struct ReadSet {
    pub points: BTreeSet<Key>,
    pub ranges: BTreeSet<KeyRange>,
}

impl ReadSet {
    pub(crate) fn touches(&self, key: &[u8]) -> bool {
        self.points.contains(key) || self.ranges.iter().any(|range| range.contains(key))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictKind { WriteWrite, ReadWrite, Predicate }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum DependencyKind { WriteRead, ReadWrite, WriteWrite }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Dependency {
    pub earlier: Generation,
    pub later: Generation,
    pub kind: DependencyKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub key: Key,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangeBatch {
    pub generation: Generation,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChangeFeed {
    Batches(Vec<ChangeBatch>),
    ResetRequired { current: Generation },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryStats {
    pub oldest_active: Option<Generation>,
    pub retained_commits: usize,
    pub tracked_keys: usize,
    pub feed_batches: usize,
    pub feed_bytes: usize,
}

#[derive(Clone)]
struct Record {
    generation: Generation,
    reads: ReadSet,
    writes: BTreeSet<Key>,
}

#[derive(Clone)]
pub(crate) struct History {
    latest: BTreeMap<Key, Generation>,
    commits: VecDeque<Arc<Record>>,
    edges: Vec<Dependency>,
    feed: VecDeque<(Arc<ChangeBatch>, usize)>,
    feed_floor: Generation,
    feed_bytes: usize,
}

impl Default for History {
    fn default() -> Self { Self::new(Generation(0)) }
}

impl History {
    pub fn new(base: Generation) -> Self {
        Self { latest: BTreeMap::new(), commits: VecDeque::new(), edges: Vec::new(),
            feed: VecDeque::new(), feed_floor: base, feed_bytes: 0 }
    }

    pub fn conflict(&self, base: Generation, reads: &ReadSet, writes: &BTreeMap<Key, Option<Value>>) -> Option<(ConflictKind, Key)> {
        let newer = |key: &&Key| self.latest.get(*key).is_some_and(|&g| g > base);
        if let Some(key) = writes.keys().find(newer) { return Some((ConflictKind::WriteWrite, key.clone())); }
        if let Some(key) = reads.points.iter().find(newer) { return Some((ConflictKind::ReadWrite, key.clone())); }
        for range in &reads.ranges {
            if let Some((key, _)) = self.latest.range::<[u8], _>(range.bounds()).find(|(_, g)| **g > base) {
                return Some((ConflictKind::Predicate, key.clone()));
            }
        }
        None
    }

    pub fn record(&mut self, generation: Generation, reads: ReadSet, writes: BTreeSet<Key>, changes: Vec<Change>) {
        // Edges describe conflicts among retained committed writers. Accepted
        // edges always point forward in commit order by construction.
        for prior in &self.commits {
            let kinds = [
                (DependencyKind::WriteRead, prior.writes.iter().any(|key| reads.touches(key))),
                (DependencyKind::ReadWrite, writes.iter().any(|key| prior.reads.touches(key))),
                (DependencyKind::WriteWrite, writes.iter().any(|key| prior.writes.contains(key))),
            ];
            for (kind, present) in kinds {
                if present { self.edges.push(Dependency { earlier: prior.generation, later: generation, kind }); }
            }
        }
        for key in &writes { self.latest.insert(key.clone(), generation); }
        self.commits.push_back(Arc::new(Record { generation, reads, writes }));
        let size = batch_size(&changes);
        if size > FEED_BYTES {
            self.feed.clear();
            self.feed_bytes = 0;
            self.feed_floor = generation;
        } else {
            while self.feed.len() >= FEED_CAPACITY || self.feed_bytes + size > FEED_BYTES {
                if let Some((old, bytes)) = self.feed.pop_front() {
                    self.feed_floor = old.generation;
                    self.feed_bytes -= bytes;
                }
            }
            self.feed.push_back((Arc::new(ChangeBatch { generation, changes }), size));
            self.feed_bytes += size;
        }
    }

    pub fn prune(&mut self, cutoff: Generation) {
        while self.commits.front().is_some_and(|record| record.generation <= cutoff) {
            let record = self.commits.pop_front().unwrap();
            for key in &record.writes {
                if self.latest.get(key) == Some(&record.generation) { self.latest.remove(key); }
            }
        }
        self.edges.retain(|edge| edge.earlier > cutoff);
    }

    pub fn dependencies(&self) -> Vec<Dependency> { self.edges.clone() }

    pub fn stats(&self, oldest_active: Option<Generation>) -> HistoryStats {
        HistoryStats { oldest_active, retained_commits: self.commits.len(), tracked_keys: self.latest.len(),
            feed_batches: self.feed.len(), feed_bytes: self.feed_bytes }
    }

    pub fn changes_since(&self, after: Generation, current: Generation) -> ChangeFeed {
        if after < self.feed_floor { return ChangeFeed::ResetRequired { current }; }
        ChangeFeed::Batches(self.feed.iter().filter(|(b, _)| b.generation > after).map(|(b, _)| b.as_ref().clone()).collect())
    }
}

fn batch_size(changes: &[Change]) -> usize {
    changes.iter().fold(32usize, |n, c| n.saturating_add(64)
        .saturating_add(c.key.len()).saturating_add(c.before.as_ref().map_or(0, Vec::len))
        .saturating_add(c.after.as_ref().map_or(0, Vec::len)))
}

mod persistent {
    use super::*;
    use calamus_tree::TreeError;

    fn corrupt() -> TreeError { TreeError::Corrupt("invalid logical change feed") }
    fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8], TreeError> {
        if n > input.len() { return Err(corrupt()); }
        let (head, tail) = input.split_at(n);
        *input = tail;
        Ok(head)
    }
    fn u32_at(input: &mut &[u8]) -> Result<u32, TreeError> {
        Ok(u32::from_le_bytes(take(input,4)?.try_into().unwrap()))
    }
    fn u64_at(input: &mut &[u8]) -> Result<u64, TreeError> {
        Ok(u64::from_le_bytes(take(input,8)?.try_into().unwrap()))
    }
    fn put_bytes(out: &mut Vec<u8>, bytes: Option<&[u8]>) -> Result<(), TreeError> {
        match bytes {
            None => out.extend_from_slice(&u32::MAX.to_le_bytes()),
            Some(bytes) => {
                let len = u32::try_from(bytes.len()).map_err(|_| TreeError::EntryTooLarge)?;
                if len == u32::MAX { return Err(TreeError::EntryTooLarge); }
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(bytes);
            }
        }
        Ok(())
    }
    fn get_bytes(input: &mut &[u8]) -> Result<Option<Vec<u8>>, TreeError> {
        let n = u32_at(input)?;
        if n == u32::MAX { return Ok(None); }
        Ok(Some(take(input,n as usize)?.to_vec()))
    }

    type FeedSegments=(Vec<u8>,Vec<(u64,Vec<u8>)>);
    impl History {
        #[cfg(test)]
        pub(crate) fn encode_feed(&self) -> Result<Vec<u8>, TreeError> {
            let (mut out,parts)=self.encode_feed_segments()?;for (_,part) in parts{out.extend(part);}Ok(out)
        }
        pub(crate) fn encode_feed_segments(&self)->Result<FeedSegments,TreeError>{
            let mut out = b"CF01".to_vec();
            out.extend_from_slice(&self.feed_floor.0.to_le_bytes());
            out.extend_from_slice(&(self.feed.len() as u32).to_le_bytes());
            let prefix=out;let mut parts=Vec::new();
            for (batch, _) in &self.feed {
                let mut out=Vec::new();
                out.extend_from_slice(&batch.generation.0.to_le_bytes());
                out.extend_from_slice(&u32::try_from(batch.changes.len()).map_err(|_| TreeError::EntryTooLarge)?.to_le_bytes());
                for change in &batch.changes {
                    put_bytes(&mut out, Some(&change.key))?;
                    put_bytes(&mut out, change.before.as_deref())?;
                    put_bytes(&mut out, change.after.as_deref())?;
                }
                parts.push((batch.generation.0,out));
            }
            Ok((prefix,parts))
        }

        pub(crate) fn restore_feed(current: Generation, mut input: &[u8]) -> Result<Self, TreeError> {
            let mut history = Self::new(current);
            if input.is_empty() { return Ok(history); }
            if input.len() > FEED_BYTES + 16 || take(&mut input,4)? != b"CF01" { return Err(corrupt()); }
            let floor = Generation(u64_at(&mut input)?);
            let count = u32_at(&mut input)? as usize;
            if floor > current || count > FEED_CAPACITY { return Err(corrupt()); }
            history.feed_floor = floor;
            let mut previous = floor;
            for _ in 0..count {
                let generation = Generation(u64_at(&mut input)?);
                let n = u32_at(&mut input)? as usize;
                if previous.next() != Some(generation) || generation > current || n > input.len()/12 {
                    return Err(corrupt());
                }
                let mut changes = Vec::new();
                for _ in 0..n {
                    let key = get_bytes(&mut input)?.ok_or_else(corrupt)?;
                    let before = get_bytes(&mut input)?;
                    let after = get_bytes(&mut input)?;
                    if before == after || changes.last().is_some_and(|c: &Change| c.key >= key) { return Err(corrupt()); }
                    changes.push(Change { key, before, after });
                }
                let size = batch_size(&changes);
                history.feed_bytes = history.feed_bytes.checked_add(size).ok_or_else(corrupt)?;
                if history.feed_bytes > FEED_BYTES { return Err(corrupt()); }
                history.feed.push_back((Arc::new(ChangeBatch { generation, changes }), size));
                previous = generation;
            }
            if !input.is_empty() || previous != current { return Err(corrupt()); }
            Ok(history)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn feed_roundtrip_and_truncated_rejection() {
            let mut h = History::new(Generation(0));
            h.record(Generation(1), ReadSet::default(), BTreeSet::new(), vec![Change {
                key: b"x".to_vec(), before: None, after: Some(vec![1; 100]),
            }]);
            let bytes = h.encode_feed().unwrap();
            let restored = History::restore_feed(Generation(1), &bytes).unwrap();
            assert_eq!(h.changes_since(Generation(0),Generation(1)), restored.changes_since(Generation(0),Generation(1)));
            for n in 1..bytes.len() { assert!(History::restore_feed(Generation(1), &bytes[..n]).is_err()); }
        }
    }
}
