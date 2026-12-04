//! A binary min-heap of (key, node) pairs for the flow analysis. Equal keys leave in the order of
//! their node numbers, so the flood visits nodes in one order whatever order they were pushed in.

use golf_sim_base::{Real, variant::single};

pub struct MinHeap {
    keys: Vec<Real>,
    nodes: Vec<i32>,
}

impl MinHeap {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            keys: Vec::with_capacity(capacity),
            nodes: Vec::with_capacity(capacity),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn before(a: (Real, i32), b: (Real, i32)) -> bool {
        a.0 < b.0 || (a.0 == b.0 && a.1 < b.1)
    }

    /// The heap keeps its keys in single precision, as the reference's packed array does.
    pub fn push(&mut self, key: Real, node: i32) {
        let key = single(key);
        self.keys.push(key);
        self.nodes.push(node);
        let mut at = self.nodes.len() - 1;
        while at > 0 {
            let parent = (at - 1) / 2;
            if Self::before((self.keys[parent], self.nodes[parent]), (key, node)) {
                break;
            }
            self.keys[at] = self.keys[parent];
            self.nodes[at] = self.nodes[parent];
            at = parent;
        }
        self.keys[at] = key;
        self.nodes[at] = node;
    }

    /// The node with the least key, and its key. `None` when the heap is empty.
    pub fn pop(&mut self) -> Option<(i32, Real)> {
        let top = (*self.nodes.first()?, self.keys[0]);
        let (key, node) = (self.keys.pop()?, self.nodes.pop()?);
        let count = self.nodes.len();
        if count == 0 {
            return Some(top);
        }
        let mut at = 0;
        loop {
            let mut child = 2 * at + 1;
            if child >= count {
                break;
            }
            let other = child + 1;
            if other < count
                && Self::before(
                    (self.keys[other], self.nodes[other]),
                    (self.keys[child], self.nodes[child]),
                )
            {
                child = other;
            }
            if Self::before((key, node), (self.keys[child], self.nodes[child])) {
                break;
            }
            self.keys[at] = self.keys[child];
            self.nodes[at] = self.nodes[child];
            at = child;
        }
        self.keys[at] = key;
        self.nodes[at] = node;
        Some(top)
    }
}

#[cfg(test)]
mod tests {
    use super::MinHeap;

    #[test]
    fn equal_keys_leave_in_node_order() {
        let mut heap = MinHeap::with_capacity(2);
        for (key, node) in [(3.0, 9), (1.0, 4), (3.0, 2), (1.0, 7), (0.5, 8), (3.0, 5)] {
            heap.push(key, node);
        }
        let mut order = Vec::new();
        while let Some((node, key)) = heap.pop() {
            order.push((key, node));
        }
        assert_eq!(
            order,
            [(0.5, 8), (1.0, 4), (1.0, 7), (3.0, 2), (3.0, 5), (3.0, 9)]
        );
    }
}
