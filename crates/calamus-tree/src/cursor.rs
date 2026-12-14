use crate::{Row, Tree, TreeError, node::{Child, Node, StoredRow, child_index}};

/// Stack-based snapshot cursor. No mutable leaf sibling links.
/// Errors terminate the iterator after being returned once.
pub struct Cursor {
    tree: Tree,
    lower: Option<Vec<u8>>,
    prefix: Option<Vec<u8>>,
    stack: Vec<(u16, std::vec::IntoIter<Child>)>,
    leaf: std::vec::IntoIter<StoredRow>,
    started: bool,
    done: bool,
}

impl Cursor {
    pub(crate) fn new(tree: Tree, lower: Option<Vec<u8>>, prefix: Option<Vec<u8>>) -> Self {
        Self { tree, lower, prefix, stack: Vec::new(), leaf: Vec::new().into_iter(), started: false, done: false }
    }

    fn descend(&mut self, mut node: Node, seek: bool) -> Result<(), TreeError> {
        loop {
            match node {
                Node::Leaf(mut rows) => {
                    if seek {
                        if let Some(lower) = &self.lower {
                            let i = rows.partition_point(|(key, _)| key < lower);
                            drop(rows.drain(..i));
                        }
                    }
                    self.leaf = rows.into_iter();
                    return Ok(());
                }
                Node::Branch { level, children } => {
                    let i = if seek { self.lower.as_ref().map_or(0, |lower| child_index(&children, lower)) } else { 0 };
                    let mut remaining = children.into_iter();
                    let child = remaining.nth(i).ok_or(TreeError::Corrupt("empty branch"))?;
                    self.stack.push((level - 1, remaining));
                    node = self.tree.store.read_child(&child, level - 1)?;
                }
            }
        }
    }

    fn advance(&mut self) -> Result<Option<Row>, TreeError> {
        if !self.started {
            self.started = true;
            if let Some(id) = self.tree.root {
                let node = self.tree.store.read(id)?;
                self.descend(node, true)?;
            } else {
                return Ok(None);
            }
        }
        loop {
            if let Some(row) = self.leaf.next() {
                if self.prefix.as_ref().is_some_and(|p| !row.0.starts_with(p)) {
                    return Ok(None);
                }
                return Ok(Some((row.0, self.tree.store.value(&row.1)?)));
            }
            let Some((level, remaining)) = self.stack.last_mut() else { return Ok(None) };
            if let Some(child) = remaining.next() {
                let node = self.tree.store.read_child(&child, *level)?;
                self.descend(node, false)?;
            } else {
                self.stack.pop();
            }
        }
    }
}

impl Iterator for Cursor {
    type Item = Result<Row, TreeError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.advance() {
            Ok(Some(row)) => Some(Ok(row)),
            Ok(None) => { self.done = true; None }
            Err(error) => { self.done = true; Some(Err(error)) }
        }
    }
}

impl std::iter::FusedIterator for Cursor {}
