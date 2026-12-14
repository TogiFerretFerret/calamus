use crate::{Key, Row, TreeError};
use calamus_types::PageId;

pub(crate) const LEAF: u16 = 10;
pub(crate) const BRANCH: u16 = 11;
pub(crate) const NODE_HEADER: usize = 4;
pub(crate) const MAX_LEVEL: u16 = 64;

#[derive(Clone, Debug)]
pub(crate) struct Child {
    pub min: Key,
    pub id: PageId,
}

pub(crate) enum Node {
    Leaf(Vec<Row>),
    Branch { level: u16, children: Vec<Child> },
}

impl Node {
    pub fn level(&self) -> u16 {
        match self {
            Self::Leaf(_) => 0,
            Self::Branch { level, .. } => *level,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Leaf(rows) => rows.len(),
            Self::Branch { children, .. } => children.len(),
        }
    }

    pub fn min(&self) -> Option<&Key> {
        match self {
            Self::Leaf(rows) => rows.first().map(|row| &row.0),
            Self::Branch { children, .. } => children.first().map(|child| &child.min),
        }
    }

    fn entry_size(&self, i: usize) -> usize {
        match self {
            Self::Leaf(rows) => 8 + rows[i].0.len() + rows[i].1.len(),
            Self::Branch { children, .. } => 12 + children[i].min.len(),
        }
    }

    pub fn size(&self) -> usize {
        NODE_HEADER + (0..self.len()).map(|i| self.entry_size(i)).sum::<usize>()
    }

    pub fn split(&mut self, at: usize) -> Self {
        match self {
            Self::Leaf(rows) => Self::Leaf(rows.split_off(at)),
            Self::Branch { level, children } => Self::Branch { level: *level, children: children.split_off(at) },
        }
    }

    pub fn append(&mut self, other: Self) -> Result<(), TreeError> {
        match (self, other) {
            (Self::Leaf(a), Self::Leaf(mut b)) => a.append(&mut b),
            (Self::Branch { level: a, children: left }, Self::Branch { level: b, children: mut right }) if *a == b => left.append(&mut right),
            _ => return Err(TreeError::Corrupt("sibling level mismatch")),
        }
        Ok(())
    }

    /// Choose the byte-balanced split that fits on two pages.
    pub fn split_index(&self, capacity: usize) -> Result<usize, TreeError> {
        let total = self.size();
        let mut left = NODE_HEADER;
        let mut best = None;
        for i in 1..self.len() {
            left += self.entry_size(i - 1);
            let right = total - left + NODE_HEADER;
            if left <= capacity && right <= capacity {
                let imbalance = left.abs_diff(right);
                if best.is_none_or(|(score, _)| imbalance < score) {
                    best = Some((imbalance, i));
                }
            }
        }
        best.map(|(_, i)| i).ok_or(TreeError::EntryTooLarge)
    }

    pub fn encode(&self) -> Result<(u16, Vec<u8>), TreeError> {
        let count = u16::try_from(self.len()).map_err(|_| TreeError::EntryTooLarge)?;
        if count == 0 || self.level() > MAX_LEVEL {
            return Err(TreeError::Corrupt("invalid node cardinality or level"));
        }
        let mut out = Vec::with_capacity(self.size());
        out.extend_from_slice(&self.level().to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        let kind = match self {
            Self::Leaf(rows) => {
                for (key, value) in rows {
                    put_len(&mut out, key.len())?;
                    put_len(&mut out, value.len())?;
                    out.extend_from_slice(key);
                    out.extend_from_slice(value);
                }
                LEAF
            }
            Self::Branch { children, .. } => {
                for child in children {
                    put_len(&mut out, child.min.len())?;
                    out.extend_from_slice(&child.id.0.to_le_bytes());
                    out.extend_from_slice(&child.min);
                }
                BRANCH
            }
        };
        Ok((kind, out))
    }

    pub fn decode(kind: u16, mut input: &[u8], parent: PageId, max_entry: usize) -> Result<Self, TreeError> {
        let level = u16::from_le_bytes(take(&mut input, 2)?.try_into().unwrap());
        let count = u16::from_le_bytes(take(&mut input, 2)?.try_into().unwrap()) as usize;
        if count == 0 || level > MAX_LEVEL {
            return Err(TreeError::Corrupt("invalid node count or level"));
        }
        let node = match (kind, level) {
            (LEAF, 0) => {
                if count > input.len() / 8 {
                    return Err(TreeError::Corrupt("invalid leaf count"));
                }
                let mut rows: Vec<Row> = Vec::with_capacity(count);
                for _ in 0..count {
                    let k = get_len(&mut input)?;
                    let v = get_len(&mut input)?;
                    if k.checked_add(v).and_then(|n| n.checked_add(8)).is_none_or(|n| n > max_entry)
                        || k.checked_add(12).is_none_or(|n| n > max_entry) {
                        return Err(TreeError::Corrupt("oversized leaf entry"));
                    }
                    let key = take(&mut input, k)?.to_vec();
                    let value = take(&mut input, v)?.to_vec();
                    if rows.last().is_some_and(|(prev, _)| prev >= &key) {
                        return Err(TreeError::Corrupt("unsorted leaf keys"));
                    }
                    rows.push((key, value));
                }
                Self::Leaf(rows)
            }
            (BRANCH, 1..=MAX_LEVEL) => {
                if count > input.len() / 12 {
                    return Err(TreeError::Corrupt("invalid branch count"));
                }
                let mut children: Vec<Child> = Vec::with_capacity(count);
                for _ in 0..count {
                    let k = get_len(&mut input)?;
                    let id = PageId(u64::from_le_bytes(take(&mut input, 8)?.try_into().unwrap()));
                    if id.0 < 2 || id >= parent || k.checked_add(12).is_none_or(|n| n > max_entry) {
                        return Err(TreeError::Corrupt("invalid child reference"));
                    }
                    let min = take(&mut input, k)?.to_vec();
                    if children.last().is_some_and(|prev| prev.min >= min) {
                        return Err(TreeError::Corrupt("unsorted separators"));
                    }
                    children.push(Child { min, id });
                }
                Self::Branch { level, children }
            }
            _ => return Err(TreeError::Corrupt("invalid node type or level")),
        };
        if !input.is_empty() {
            return Err(TreeError::Corrupt("trailing node data"));
        }
        Ok(node)
    }
}

pub(crate) fn child_index(children: &[Child], key: &[u8]) -> usize {
    children.partition_point(|child| child.min.as_slice() <= key).saturating_sub(1)
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8], TreeError> {
    if count > input.len() {
        return Err(TreeError::Corrupt("truncated node"));
    }
    let (head, tail) = input.split_at(count);
    *input = tail;
    Ok(head)
}

fn put_len(out: &mut Vec<u8>, len: usize) -> Result<(), TreeError> {
    out.extend_from_slice(&u32::try_from(len).map_err(|_| TreeError::EntryTooLarge)?.to_le_bytes());
    Ok(())
}

fn get_len(input: &mut &[u8]) -> Result<usize, TreeError> {
    Ok(u32::from_le_bytes(take(input, 4)?.try_into().unwrap()) as usize)
}
