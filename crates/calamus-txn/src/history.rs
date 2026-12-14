use calamus_tree::{Key, Value};
use calamus_types::Generation;
use std::{collections::{BTreeMap, BTreeSet, VecDeque}, ops::Bound};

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

#[derive(Default)]
pub(crate) struct ReadSet {
    pub points: BTreeSet<Key>,
    pub ranges: BTreeSet<KeyRange>,
}

impl ReadSet {
    fn touches(&self, key: &[u8]) -> bool {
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

struct Record {
    generation: Generation,
    reads: ReadSet,
    writes: BTreeSet<Key>,
}

pub(crate) struct History {
    latest: BTreeMap<Key, Generation>,
    commits: VecDeque<Record>,
    edges: Vec<Dependency>,
    feed: VecDeque<(ChangeBatch, usize)>,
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
        self.commits.push_back(Record { generation, reads, writes });
        let size = changes.iter().fold(32usize, |n, c| n.saturating_add(64)
            .saturating_add(c.key.len()).saturating_add(c.before.as_ref().map_or(0, Vec::len))
            .saturating_add(c.after.as_ref().map_or(0, Vec::len)));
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
            self.feed.push_back((ChangeBatch { generation, changes }, size));
            self.feed_bytes += size;
        }
    }

    pub fn prune(&mut self, cutoff: Generation) {
        while self.commits.front().is_some_and(|record| record.generation <= cutoff) {
            let record = self.commits.pop_front().unwrap();
            for key in record.writes {
                if self.latest.get(&key) == Some(&record.generation) { self.latest.remove(&key); }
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
        ChangeFeed::Batches(self.feed.iter().filter(|(b, _)| b.generation > after).map(|(b, _)| b.clone()).collect())
    }
}
