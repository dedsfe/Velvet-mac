//! How the panes of a workspace share the screen: a binary tree of splits.
//! `Row` puts two panes side by side, `Col` stacks them.

use gpui::{point, px, size, Bounds, Pixels};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dir {
    Row,
    Col,
}

#[derive(Clone, Debug)]
pub enum Node {
    Leaf(u64),
    Split { dir: Dir, ratio: f32, a: Box<Node>, b: Box<Node> },
}

/// A draggable seam between two halves. `path` walks the tree (false = a, true = b).
#[derive(Clone, Debug)]
pub struct Divider {
    pub path: Vec<bool>,
    pub dir: Dir,
    /// The whole split's rect, so a drag can turn a mouse position into a ratio.
    pub area: Bounds<Pixels>,
    /// The thin hit strip.
    pub hit: Bounds<Pixels>,
}

pub const GAP: f32 = 10.0;

impl Node {
    pub fn contains(&self, id: u64) -> bool {
        match self {
            Node::Leaf(l) => *l == id,
            Node::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    pub fn leaves(&self, out: &mut Vec<u64>) {
        match self {
            Node::Leaf(l) => out.push(*l),
            Node::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    /// Puts `new` next to `target`: after it (right/below) or before it (left/above).
    pub fn split(&mut self, target: u64, new: u64, dir: Dir, after: bool) -> bool {
        match self {
            Node::Leaf(l) if *l == target => {
                let (a, b) = if after { (Node::Leaf(target), Node::Leaf(new)) } else { (Node::Leaf(new), Node::Leaf(target)) };
                *self = Node::Split { dir, ratio: 0.5, a: Box::new(a), b: Box::new(b) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => a.split(target, new, dir, after) || b.split(target, new, dir, after),
        }
    }

    /// Removes a pane; its sibling takes the freed space. `None` when the tree empties.
    pub fn remove(self, id: u64) -> Option<Node> {
        match self {
            Node::Leaf(l) if l == id => None,
            Node::Leaf(_) => Some(self),
            Node::Split { dir, ratio, a, b } => match (a.remove(id), b.remove(id)) {
                (Some(a), Some(b)) => Some(Node::Split { dir, ratio, a: Box::new(a), b: Box::new(b) }),
                (Some(n), None) | (None, Some(n)) => Some(n),
                (None, None) => None,
            },
        }
    }

    /// Equal shares, `items` laid out along `dir`.
    fn chain(mut items: Vec<Node>, dir: Dir) -> Node {
        if items.len() == 1 {
            return items.pop().unwrap();
        }
        let k = items.len() as f32;
        let first = items.remove(0);
        Node::Split { dir, ratio: 1.0 / k, a: Box::new(first), b: Box::new(Self::chain(items, dir)) }
    }

    /// Every pane the same size: rows of columns, as square as it gets.
    pub fn grid(ids: &[u64]) -> Node {
        let n = ids.len().max(1);
        let cols = (n as f32).sqrt().ceil() as usize;
        let rows: Vec<Node> = ids.chunks(cols).map(|r| Self::chain(r.iter().map(|&i| Node::Leaf(i)).collect(), Dir::Row)).collect();
        Self::chain(rows, Dir::Col)
    }

    /// Gives pane `id` this share (0..1) of the nearest split holding it (`dir` = only splits
    /// that way: Row = width, Col = height). False when there's no such split.
    pub fn share(&mut self, id: u64, want: Option<Dir>, r: f32) -> bool {
        let Node::Split { dir, ratio, a, b } = self else { return false };
        let (in_a, in_b) = (a.contains(id), b.contains(id));
        if !in_a && !in_b {
            return false;
        }
        // The deepest split first.
        if (if in_a { a.share(id, want, r) } else { b.share(id, want, r) }) {
            return true;
        }
        if want.is_some_and(|w| w != *dir) {
            return false;
        }
        *ratio = (if in_a { r } else { 1.0 - r }).clamp(0.12, 0.88);
        true
    }

    pub fn set_ratio(&mut self, path: &[bool], r: f32) {
        if let Node::Split { ratio, a, b, .. } = self {
            match path.first() {
                None => *ratio = r.clamp(0.12, 0.88),
                Some(false) => a.set_ratio(&path[1..], r),
                Some(true) => b.set_ratio(&path[1..], r),
            }
        }
    }

    pub fn layout(&self, r: Bounds<Pixels>, panes: &mut Vec<(u64, Bounds<Pixels>)>, dividers: &mut Vec<Divider>, path: &mut Vec<bool>) {
        match self {
            Node::Leaf(id) => panes.push((*id, r)),
            Node::Split { dir, ratio, a, b } => {
                let (x, y) = (f32::from(r.origin.x), f32::from(r.origin.y));
                let (w, h) = (f32::from(r.size.width), f32::from(r.size.height));
                let (ra, rb, hit) = match dir {
                    Dir::Row => {
                        let wa = ((w - GAP) * ratio).round();
                        (
                            Bounds::new(point(px(x), px(y)), size(px(wa), px(h))),
                            Bounds::new(point(px(x + wa + GAP), px(y)), size(px(w - wa - GAP), px(h))),
                            Bounds::new(point(px(x + wa), px(y)), size(px(GAP), px(h))),
                        )
                    }
                    Dir::Col => {
                        let ha = ((h - GAP) * ratio).round();
                        (
                            Bounds::new(point(px(x), px(y)), size(px(w), px(ha))),
                            Bounds::new(point(px(x), px(y + ha + GAP)), size(px(w), px(h - ha - GAP))),
                            Bounds::new(point(px(x), px(y + ha)), size(px(w), px(GAP))),
                        )
                    }
                };
                dividers.push(Divider { path: path.clone(), dir: *dir, area: r, hit });
                path.push(false);
                a.layout(ra, panes, dividers, path);
                path.pop();
                path.push(true);
                b.layout(rb, panes, dividers, path);
                path.pop();
            }
        }
    }
}
