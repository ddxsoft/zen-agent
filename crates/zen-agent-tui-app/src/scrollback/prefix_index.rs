#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeightLookup {
    pub segment_index: usize,
    pub visited_nodes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrefixHeightIndex {
    heights: Vec<u32>,
    tree: Vec<u64>,
}

impl PrefixHeightIndex {
    pub fn rebuild(&mut self, heights: impl IntoIterator<Item = u32>) {
        self.heights = heights.into_iter().collect();
        self.tree = vec![0; self.heights.len() + 1];
        for index in 0..self.heights.len() {
            self.add(index, i64::from(self.heights[index]));
        }
    }

    pub fn update(&mut self, index: usize, height: u32) {
        let old = self.heights[index];
        self.heights[index] = height;
        self.add(index, i64::from(height) - i64::from(old));
    }

    pub fn prefix_height(&self, end_exclusive: usize) -> u64 {
        let mut index = end_exclusive.min(self.heights.len());
        let mut sum = 0_u64;
        while index > 0 {
            sum += self.tree[index];
            index &= index - 1;
        }
        sum
    }

    pub fn total_height(&self) -> u64 {
        self.prefix_height(self.heights.len())
    }

    pub fn len(&self) -> usize {
        self.heights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    pub fn lower_bound(&self, row: u64) -> HeightLookup {
        if self.heights.is_empty() {
            return HeightLookup {
                segment_index: 0,
                visited_nodes: 0,
            };
        }
        let target = row.min(self.total_height().saturating_sub(1));
        let mut index = 0_usize;
        let mut sum = 0_u64;
        let mut bit = 1_usize << self.heights.len().ilog2();
        let mut visited_nodes = 0;
        while bit != 0 {
            let next = index + bit;
            visited_nodes += 1;
            if next < self.tree.len() && sum + self.tree[next] <= target {
                index = next;
                sum += self.tree[next];
            }
            bit >>= 1;
        }
        HeightLookup {
            segment_index: index.min(self.heights.len() - 1),
            visited_nodes,
        }
    }

    fn add(&mut self, zero_based: usize, delta: i64) {
        let mut index = zero_based + 1;
        while index < self.tree.len() {
            if delta >= 0 {
                self.tree[index] += delta as u64;
            } else {
                self.tree[index] -= delta.unsigned_abs();
            }
            index += index & index.wrapping_neg();
        }
    }
}
