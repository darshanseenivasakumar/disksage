//! The finished scan as a flat "arena": every file and folder is one `Node`
//! in a single `Vec`, and a folder's children sit next to each other, already
//! sorted biggest-first. Looking up a folder's children is a slice, not a search.

use std::collections::VecDeque;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    File,
    Dir,
    /// Junction or symlink: listed, never entered.
    Link,
    /// Folder Windows refused to let us read.
    Denied,
}

/// Tree shape produced by the walker before flattening.
#[derive(Debug)]
pub struct TmpNode {
    pub name: Box<str>,
    pub kind: NodeKind,
    pub size: u64,
    pub logical: u64,
    pub files: u64,
    pub modified_ms: i64,
    pub accessed_ms: i64,
    pub children: Vec<TmpNode>,
}

impl TmpNode {
    pub fn leaf(name: &str, kind: NodeKind, size: u64, logical: u64, modified_ms: i64) -> Self {
        Self {
            name: name.into(),
            kind,
            size,
            logical,
            files: u64::from(kind == NodeKind::File),
            modified_ms,
            accessed_ms: modified_ms,
            children: Vec::new(),
        }
    }

    pub fn with_accessed(mut self, accessed_ms: i64) -> Self {
        self.accessed_ms = accessed_ms;
        self
    }

    /// A folder whose totals are the sum of its children.
    pub fn dir(name: &str, modified_ms: i64, children: Vec<TmpNode>) -> Self {
        Self {
            name: name.into(),
            kind: NodeKind::Dir,
            size: children.iter().map(|child| child.size).sum(),
            logical: children.iter().map(|child| child.logical).sum(),
            files: children.iter().map(|child| child.files).sum(),
            modified_ms,
            accessed_ms: modified_ms,
            children,
        }
    }
}

#[derive(Debug)]
pub struct Node {
    pub name: Box<str>,
    pub kind: NodeKind,
    pub parent: u32,
    pub first_child: u32,
    pub child_count: u32,
    /// Size on disk, including everything below this node.
    pub size: u64,
    pub logical: u64,
    pub files: u64,
    pub modified_ms: i64,
    pub accessed_ms: i64,
}

pub const NO_PARENT: u32 = u32::MAX;

#[derive(Debug)]
pub struct ScanTree {
    nodes: Vec<Node>,
}

impl ScanTree {
    /// Flattens breadth-first so siblings end up contiguous.
    pub fn from_tmp(root: TmpNode) -> Self {
        let mut nodes = Vec::new();
        let mut pending: VecDeque<Vec<TmpNode>> = VecDeque::new();

        let push = |nodes: &mut Vec<Node>, tmp: TmpNode, parent: u32| -> Vec<TmpNode> {
            nodes.push(Node {
                name: tmp.name,
                kind: tmp.kind,
                parent,
                first_child: 0,
                child_count: 0,
                size: tmp.size,
                logical: tmp.logical,
                files: tmp.files,
                modified_ms: tmp.modified_ms,
                accessed_ms: tmp.accessed_ms,
            });
            tmp.children
        };

        let root_children = push(&mut nodes, root, NO_PARENT);
        pending.push_back(root_children);

        let mut index = 0usize;
        while let Some(mut children) = pending.pop_front() {
            children.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
            nodes[index].first_child = nodes.len() as u32;
            nodes[index].child_count = children.len() as u32;
            for child in children {
                let grandchildren = push(&mut nodes, child, index as u32);
                pending.push_back(grandchildren);
            }
            index += 1;
        }

        Self { nodes }
    }

    /// Rebuilds a tree from stored nodes (the SQLite cache), rejecting
    /// anything whose parent/child links do not line up.
    pub fn from_nodes(nodes: Vec<Node>) -> Option<Self> {
        let len = nodes.len() as u64;
        if nodes.is_empty() || nodes[0].parent != NO_PARENT {
            return None;
        }
        for (index, node) in nodes.iter().enumerate() {
            let end = u64::from(node.first_child) + u64::from(node.child_count);
            if node.child_count > 0 && (end > len || node.first_child as usize <= index) {
                return None;
            }
            if index > 0 && node.parent as usize >= index {
                return None;
            }
        }
        Some(Self { nodes })
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn root(&self) -> &Node {
        &self.nodes[0]
    }

    pub fn get(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    /// Children of `id` as `(child_id, node)`, biggest first.
    pub fn children(&self, id: u32) -> impl Iterator<Item = (u32, &Node)> {
        let (start, count) = self
            .get(id)
            .map(|node| (node.first_child, node.child_count))
            .unwrap_or((0, 0));
        (start..start + count).map(move |child| (child, &self.nodes[child as usize]))
    }

    /// Full path of a node, rebuilt by walking up to the root.
    pub fn path_of(&self, id: u32) -> Option<String> {
        let mut parts = Vec::new();
        let mut current = id;
        loop {
            let node = self.get(current)?;
            parts.push(&*node.name);
            if node.parent == NO_PARENT {
                break;
            }
            current = node.parent;
        }
        parts.reverse();
        let mut path = String::new();
        for part in parts {
            if !path.is_empty() && !path.ends_with('\\') {
                path.push('\\');
            }
            path.push_str(part);
        }
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ScanTree {
        let small = TmpNode::dir(
            "small",
            0,
            vec![TmpNode::leaf("a.txt", NodeKind::File, 10, 8, 0)],
        );
        let big = TmpNode::dir(
            "big",
            0,
            vec![
                TmpNode::leaf("b.bin", NodeKind::File, 300, 290, 0),
                TmpNode::leaf("c.bin", NodeKind::File, 700, 650, 0),
            ],
        );
        let root = TmpNode::dir(
            "C:\\",
            0,
            vec![small, TmpNode::leaf("mid.iso", NodeKind::File, 500, 500, 0), big],
        );
        ScanTree::from_tmp(root)
    }

    #[test]
    fn sizes_roll_up_to_the_root() {
        let tree = sample();
        assert_eq!(tree.root().size, 1510);
        assert_eq!(tree.root().logical, 1448);
        assert_eq!(tree.root().files, 4);
        assert_eq!(tree.len(), 7);
    }

    #[test]
    fn children_come_back_biggest_first() {
        let tree = sample();
        let names: Vec<&str> = tree.children(0).map(|(_, node)| &*node.name).collect();
        assert_eq!(names, ["big", "mid.iso", "small"]);

        let (big_id, _) = tree.children(0).next().unwrap();
        let inner: Vec<&str> = tree.children(big_id).map(|(_, node)| &*node.name).collect();
        assert_eq!(inner, ["c.bin", "b.bin"]);
    }

    #[test]
    fn path_is_rebuilt_from_parents() {
        let tree = sample();
        let (big_id, _) = tree.children(0).next().unwrap();
        let (file_id, _) = tree.children(big_id).next().unwrap();
        assert_eq!(tree.path_of(file_id).unwrap(), "C:\\big\\c.bin");
        assert_eq!(tree.path_of(0).unwrap(), "C:\\");
        assert!(tree.path_of(999).is_none());
    }
}
