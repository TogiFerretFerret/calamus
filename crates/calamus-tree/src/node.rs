use crate::{Key, TreeError};
use calamus_types::PageId;

pub(crate) const LEAF: u16 = 20;
pub(crate) const BRANCH: u16 = 21;
pub(crate) const OVERFLOW: u16 = 22;
pub(crate) const NODE_HEADER: usize = 4;
pub(crate) const MAX_LEVEL: u16 = 64;
pub(crate) const MAX_VALUE: usize = 64 * 1024 * 1024;
const OVERFLOW_FLAG: u32 = 1 << 31;

#[derive(Clone, Debug)]
pub(crate) struct Child {
    pub min: Key,
    pub id: PageId,
}

#[derive(Clone, Debug)]
pub(crate) enum Cell {
    Inline(Vec<u8>),
    Overflow { head: PageId, len: usize },
}

pub(crate) type StoredRow = (Key, Cell);

#[derive(Clone)]
pub(crate) enum Node {
    Leaf(Vec<StoredRow>),
    Branch { level: u16, children: Vec<Child> },
}

fn common(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

impl Node {
    pub fn level(&self) -> u16 {
        match self { Self::Leaf(_) => 0, Self::Branch { level, .. } => *level }
    }
    pub fn len(&self) -> usize {
        match self { Self::Leaf(rows) => rows.len(), Self::Branch { children, .. } => children.len() }
    }
    pub fn min(&self) -> Option<&Key> {
        match self {
            Self::Leaf(rows) => rows.first().map(|r| &r.0),
            Self::Branch { children, .. } => children.first().map(|c| &c.min),
        }
    }
    fn key(&self, i: usize) -> &[u8] {
        match self { Self::Leaf(rows) => &rows[i].0, Self::Branch { children, .. } => &children[i].min }
    }
    fn raw_size(&self, i: usize) -> usize {
        match self {
            Self::Leaf(rows) => 10 + rows[i].0.len() + match &rows[i].1 {
                Cell::Inline(v) => v.len(), Cell::Overflow { .. } => 8,
            },
            Self::Branch { children, .. } => 14 + children[i].min.len(),
        }
    }
    fn entry_size(&self, i: usize) -> usize {
        self.raw_size(i) - if i == 0 { 0 } else { common(self.key(i - 1), self.key(i)) }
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
    pub fn split_index(&self, capacity: usize) -> Result<usize, TreeError> {
        let total = self.size();
        let mut left = NODE_HEADER;
        let mut best = None;
        for i in 1..self.len() {
            left += self.entry_size(i - 1);
            let right = total - left + NODE_HEADER + common(self.key(i - 1), self.key(i));
            if left <= capacity && right <= capacity {
                let score = left.abs_diff(right);
                if best.is_none_or(|(old, _)| score < old) { best = Some((score, i)); }
            }
        }
        best.map(|(_, i)| i).ok_or(TreeError::EntryTooLarge)
    }

    /// A compact slot directory points at front-coded records. The first
    /// key is a restart; subsequent keys share a prefix with their predecessor.
    pub fn encode(&self) -> Result<(u16, Vec<u8>), TreeError> {
        let count = u16::try_from(self.len()).map_err(|_| TreeError::EntryTooLarge)?;
        if count == 0 || self.level() > MAX_LEVEL { return Err(TreeError::Corrupt("invalid node count or level")); }
        let mut out = vec![0; NODE_HEADER + self.len() * 2];
        out[..2].copy_from_slice(&self.level().to_le_bytes());
        out[2..4].copy_from_slice(&count.to_le_bytes());
        for i in 0..self.len() {
            let offset = u16::try_from(out.len()).map_err(|_| TreeError::EntryTooLarge)?;
            out[4 + i * 2..6 + i * 2].copy_from_slice(&offset.to_le_bytes());
            let key = self.key(i);
            let prefix = if i == 0 { 0 } else { common(self.key(i - 1), key) };
            put_u16(&mut out, prefix)?;
            put_u16(&mut out, key.len() - prefix)?;
            match self {
                Self::Leaf(rows) => {
                    match &rows[i].1 {
                        Cell::Inline(value) => {
                            out.extend_from_slice(&(value.len() as u32).to_le_bytes());
                            out.extend_from_slice(&key[prefix..]);
                            out.extend_from_slice(value);
                        }
                        Cell::Overflow { head, len } => {
                            out.extend_from_slice(&((*len as u32) | OVERFLOW_FLAG).to_le_bytes());
                            out.extend_from_slice(&key[prefix..]);
                            out.extend_from_slice(&head.0.to_le_bytes());
                        }
                    }
                }
                Self::Branch { children, .. } => {
                    out.extend_from_slice(&children[i].id.0.to_le_bytes());
                    out.extend_from_slice(&key[prefix..]);
                }
            }
        }
        Ok((if self.level() == 0 { LEAF } else { BRANCH }, out))
    }

    pub fn decode(kind: u16, input: &[u8], parent: PageId, max_entry: usize) -> Result<Self, TreeError> {
        let mut header = input;
        let level = get_u16(&mut header)?;
        let count = get_u16(&mut header)? as usize;
        if count == 0 || level > MAX_LEVEL || count * 2 > header.len() {
            return Err(TreeError::Corrupt("invalid slot count or level"));
        }
        if !matches!((kind, level), (LEAF, 0) | (BRANCH, 1..=MAX_LEVEL)) {
            return Err(TreeError::Corrupt("invalid node kind"));
        }
        let data_start = NODE_HEADER + count * 2;
        let offset = |i: usize| u16::from_le_bytes(input[4 + i * 2..6 + i * 2].try_into().unwrap()) as usize;
        if offset(0) != data_start { return Err(TreeError::Corrupt("invalid first slot")); }
        let mut prev = Key::new();
        let mut rows = Vec::new();
        let mut children = Vec::new();
        for i in 0..count {
            let start = offset(i);
            let end = if i + 1 == count { input.len() } else { offset(i + 1) };
            if start < data_start || start >= end || end > input.len() {
                return Err(TreeError::Corrupt("invalid slot range"));
            }
            let mut entry = &input[start..end];
            let prefix = get_u16(&mut entry)? as usize;
            let suffix = get_u16(&mut entry)? as usize;
            if prefix > prev.len() || prefix + suffix + 14 > max_entry {
                return Err(TreeError::Corrupt("invalid key prefix or length"));
            }
            let leaf_len = if level == 0 { u32::from_le_bytes(take(&mut entry, 4)?.try_into().unwrap()) } else { 0 };
            let child = if level != 0 { Some(PageId(u64::from_le_bytes(take(&mut entry, 8)?.try_into().unwrap()))) } else { None };
            let mut key = prev[..prefix].to_vec();
            key.extend_from_slice(take(&mut entry, suffix)?);
            if i != 0 && key <= prev { return Err(TreeError::Corrupt("unordered key")); }
            if let Some(id) = child {
                if id.0 < 2 || id == parent { return Err(TreeError::Corrupt("invalid child reference")); }
                children.push(Child { min: key.clone(), id });
            } else {
                let len = (leaf_len & !OVERFLOW_FLAG) as usize;
                let cell = if leaf_len & OVERFLOW_FLAG != 0 {
                    let head = PageId(u64::from_le_bytes(take(&mut entry, 8)?.try_into().unwrap()));
                    if head.0 < 2 || head == parent || len == 0 || len > MAX_VALUE || key.len() + 18 > max_entry {
                        return Err(TreeError::Corrupt("invalid overflow reference"));
                    }
                    Cell::Overflow { head, len }
                } else {
                    if key.len() + len + 10 > max_entry { return Err(TreeError::Corrupt("oversized inline entry")); }
                    Cell::Inline(take(&mut entry, len)?.to_vec())
                };
                rows.push((key.clone(), cell));
            }
            if !entry.is_empty() { return Err(TreeError::Corrupt("trailing slot data")); }
            prev = key;
        }
        Ok(if level == 0 { Self::Leaf(rows) } else { Self::Branch { level, children } })
    }
}

pub(crate) fn child_index(children: &[Child], key: &[u8]) -> usize {
    children.partition_point(|child| child.min.as_slice() <= key).saturating_sub(1)
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8], TreeError> {
    if count > input.len() { return Err(TreeError::Corrupt("truncated node")); }
    let (head, tail) = input.split_at(count);
    *input = tail;
    Ok(head)
}

fn put_u16(out: &mut Vec<u8>, n: usize) -> Result<(), TreeError> {
    out.extend_from_slice(&u16::try_from(n).map_err(|_| TreeError::EntryTooLarge)?.to_le_bytes());
    Ok(())
}

fn get_u16(input: &mut &[u8]) -> Result<u16, TreeError> {
    Ok(u16::from_le_bytes(take(input, 2)?.try_into().unwrap()))
}
