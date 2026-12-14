//! Deterministic directed graph primitives.
//! Transaction dependency edge construction and safe history pruning are not
//! implemented. Acyclicity only describes the edges actually supplied.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub struct DiGraph<N: Ord + Copy> {
    edges: BTreeMap<N, BTreeSet<N>>,
}

impl<N: Ord + Copy> Default for DiGraph<N> {
    fn default() -> Self {
        Self { edges: BTreeMap::new() }
    }
}

impl<N: Ord + Copy> DiGraph<N> {
    pub fn add_node(&mut self, node: N) {
        self.edges.entry(node).or_default();
    }

    pub fn add_edge(&mut self, from: N, to: N) -> bool {
        self.add_node(to);
        self.edges.entry(from).or_default().insert(to)
    }

    pub fn remove_edge(&mut self, from: N, to: N) -> bool {
        self.edges.get_mut(&from).is_some_and(|edges| edges.remove(&to))
    }

    pub fn reachable(&self, from: N, to: N) -> bool {
        if !self.edges.contains_key(&from) || !self.edges.contains_key(&to) {
            return false;
        }
        let mut stack = vec![from];
        let mut seen = BTreeSet::new();
        while let Some(node) = stack.pop() {
            if node == to {
                return true;
            }
            if seen.insert(node) {
                stack.extend(self.edges[&node].iter().copied());
            }
        }
        false
    }

    /// Insert an edge only if the existing graph and resulting graph are DAGs.
    /// The baseline checks the entire graph; no incremental ordering yet.
    pub fn try_add_acyclic(&mut self, from: N, to: N) -> Result<bool, Cycle> {
        if from == to || self.topological_order().is_none() || self.reachable(to, from) {
            return Err(Cycle);
        }
        Ok(self.add_edge(from, to))
    }

    pub fn topological_order(&self) -> Option<Vec<N>> {
        let mut degrees: BTreeMap<N, usize> = self.edges.keys().map(|&n| (n, 0)).collect();
        for targets in self.edges.values() {
            for target in targets {
                *degrees.get_mut(target).expect("edge target exists") += 1;
            }
        }
        let mut ready: BTreeSet<N> = degrees.iter().filter_map(|(&n, &d)| (d == 0).then_some(n)).collect();
        let mut order = Vec::with_capacity(self.edges.len());
        while let Some(node) = ready.pop_first() {
            order.push(node);
            for target in &self.edges[&node] {
                let degree = degrees.get_mut(target).expect("edge target exists");
                *degree -= 1;
                if *degree == 0 {
                    ready.insert(*target);
                }
            }
        }
        (order.len() == self.edges.len()).then_some(order)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cycle;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_cycle_without_mutating() {
        let mut g = DiGraph::default();
        assert_eq!(g.try_add_acyclic(1, 2), Ok(true));
        assert_eq!(g.try_add_acyclic(2, 3), Ok(true));
        assert_eq!(g.try_add_acyclic(3, 1), Err(Cycle));
        assert_eq!(g.try_add_acyclic(4, 4), Err(Cycle));
        assert_eq!(g.try_add_acyclic(1, 2), Ok(false));
        assert_eq!(g.topological_order(), Some(vec![1, 2, 3]));
    }

    #[test]
    fn detects_existing_cycle() {
        let mut g = DiGraph::default();
        g.add_edge(1, 2);
        g.add_edge(2, 1);
        assert_eq!(g.topological_order(), None);
        assert_eq!(g.try_add_acyclic(3, 4), Err(Cycle));
        assert!(g.remove_edge(2, 1));
        assert_eq!(g.topological_order(), Some(vec![1, 2]));
    }
}

/** A graph whose invariant is acyclicity. Inserting a set of edges is atomic:
 * reachability is searched only from each proposed destination, not by
 * recomputing a complete topological sort on every edge. */
#[derive(Clone)]
pub struct IncrementalDag<N: Ord + Copy> {
    graph: DiGraph<N>,
}
impl<N: Ord + Copy> Default for IncrementalDag<N> {
    fn default() -> Self { Self { graph: DiGraph::default() } }
}
impl<N: Ord + Copy> IncrementalDag<N> {
    pub fn insert(&mut self, node: N, edges: impl IntoIterator<Item = (N,N)>) -> Result<(), Cycle> {
        // The public operation adds only the new node plus edges between
        // known nodes. Rejecting the set rolls back all inserted edges.
        if self.graph.edges.contains_key(&node) { return Err(Cycle); }
        self.graph.add_node(node);
        let mut added = Vec::new();
        for (from,to) in edges {
            if !self.graph.edges.contains_key(&from) || !self.graph.edges.contains_key(&to)
                || from == to || self.graph.reachable(to,from) {
                for (a,b) in added { self.graph.remove_edge(a,b); }
                self.graph.edges.remove(&node);
                return Err(Cycle);
            }
            if self.graph.add_edge(from,to) { added.push((from,to)); }
        }
        Ok(())
    }
    pub fn order(&self) -> Vec<N> { self.graph.topological_order().expect("DAG invariant") }
    pub fn reachable(&self, from: N, to: N) -> bool { self.graph.reachable(from,to) }
}
#[cfg(test)]
mod incremental_tests {
    use super::*;
    #[test]
    fn backward_edges_and_atomic_rollback() {
        let mut g = IncrementalDag::default();
        g.insert(1, []).unwrap();
        g.insert(2, [(2,1)]).unwrap();
        assert_eq!(g.order(), vec![2,1]);
        assert_eq!(g.insert(3, [(1,3),(3,2)]), Err(Cycle));
        assert_eq!(g.order(), vec![2,1]);
        g.insert(3, [(3,2)]).unwrap();
        assert!(g.reachable(3,1));
    }
}
