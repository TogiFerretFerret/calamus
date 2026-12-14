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
    /// Remove a predecessor-closed subset of eligible vertices. No retained
    /// vertex can reach a removed vertex, so a future edge pointing only
    /// out of removed vertices cannot close a cycle through this subset.
    pub fn prune_sources(&mut self,eligible:impl Fn(N)->bool)->BTreeSet<N>{
        let mut indegree:BTreeMap<N,usize>=self.graph.edges.keys().map(|&n|(n,0)).collect();
        for targets in self.graph.edges.values(){for target in targets{*indegree.get_mut(target).unwrap()+=1;}}
        let mut ready:BTreeSet<N>=indegree.iter().filter_map(|(&n,&d)|(d==0&&eligible(n)).then_some(n)).collect();
        let mut removed=BTreeSet::new();
        while let Some(node)=ready.pop_first(){
            removed.insert(node);
            for target in self.graph.edges.remove(&node).unwrap(){let d=indegree.get_mut(&target).unwrap();*d-=1;if *d==0&&eligible(target){ready.insert(target);}}
        }
        removed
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

#[cfg(test)]
mod pruning_models{
    use super::*;
    // Exhaust all DAGs with a fixed topological order on four vertices,
    // eligibility masks and possible edges for a future vertex. Eligible
    // vertices may receive no incoming edges from that future vertex.
    // The pruned graph must agree with the original on cyclic admission.
    #[test]
    fn source_compaction_preserves_cycle_admission(){
        let pairs=[(0,1),(0,2),(0,3),(1,2),(1,3),(2,3)];
        for mask in 0..64u32{
            let mut graph=IncrementalDag::default();
            for n in 0..4{graph.insert(n,pairs.iter().enumerate().filter_map(|(i,&(a,b))|(b==n&&mask&(1<<i)!=0).then_some((a,b)))).unwrap();}
            for eligible in 0..16u32{
                let mut compact=graph.clone();let removed=compact.prune_sources(|n|eligible&(1<<n)!=0);
                for incoming in 0..16u32{
                    for outgoing in 0..16u32{
                        if outgoing&eligible!=0{continue}
                        let edges=(0..4).flat_map(|n|[(incoming&(1<<n)!=0).then_some((n,4)),(outgoing&(1<<n)!=0).then_some((4,n))]).flatten().collect::<Vec<_>>();
                        let mut full=graph.clone();let mut reduced=compact.clone();
                        assert_eq!(full.insert(4,edges.iter().copied()).is_ok(),reduced.insert(4,edges.iter().copied().filter(|(a,b)|!removed.contains(a)&&!removed.contains(b))).is_ok());
                    }
                }
            }
        }
    }
}
