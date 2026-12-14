//! Experimental conservative multiversion conflict scheduler. Real-time edges
//! are included; every accepted transaction is a graph vertex, including
//! read-only transactions. A predecessor-closed set of visible vertices can be compacted.
use crate::{Generation, Key, ReadSet, Value};
use calamus_graph::IncrementalDag;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Isolation {
    #[default]
    CommitOrder,
    ExperimentalMvsg,
}

#[derive(Clone)]
struct Record {
    id: u64,
    end: u64,
    committed: Option<Generation>,
    reads: ReadSet,
    writes: BTreeSet<Key>,
}

#[derive(Clone, Default)]
pub(crate) struct Scheduler {
    graph: IncrementalDag<u64>,
    records: Vec<Record>,
}

impl Scheduler {
    pub fn accept(&mut self, id: u64, end: u64, base: Generation, committed: Option<Generation>,
        reads: &ReadSet, writes: &BTreeMap<Key, Option<Value>>) -> Result<(), calamus_graph::Cycle> {
        let mut edges = BTreeSet::new();
        for prior in &self.records {
            // Real-time: a completed transaction must precede one begun later.
            if prior.end < id { edges.insert((prior.id, id)); }
            if prior.writes.iter().any(|key| reads.touches(key)) {
                if prior.committed.is_some_and(|g| g <= base) {
                    // WR: a potentially visible preceding version.
                    edges.insert((prior.id, id));
                } else {
                    // RW: this transaction read a snapshot before that write.
                    edges.insert((id, prior.id));
                }
            }
            // RW: prior observed a version before the candidate's new write.
            if writes.keys().any(|key| prior.reads.touches(key)) { edges.insert((prior.id, id)); }
            // WW: physical version order, including tombstones.
            if writes.keys().any(|key| prior.writes.contains(key)) { edges.insert((prior.id, id)); }
        }
        self.graph.insert(id, edges)?;
        self.records.push(Record { id, end, committed, reads: reads.clone(), writes: writes.keys().cloned().collect() });
        Ok(())
    }
    pub fn compact(&mut self,oldest:Generation)->usize{
        // Any future candidate's snapshot is at least oldest. A visible
        // writer or a read-only vertex can only have outgoing edges to
        // such a candidate. Remove only a predecessor-closed subset.
        let eligible:BTreeSet<_>=self.records.iter().filter(|r|r.committed.is_none_or(|g|g<=oldest)).map(|r|r.id).collect();
        let removed=self.graph.prune_sources(|id|eligible.contains(&id));
        self.records.retain(|r|!removed.contains(&r.id));removed.len()
    }
    pub fn order(&self) -> Vec<u64> { self.graph.order() }
}
