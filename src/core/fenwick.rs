use std::collections::VecDeque;
use std::sync::Arc;

pub struct FenwickTree {
    heights: Vec<f64>,
    tree: Vec<f64>, // 1-based BIT
}

impl FenwickTree {
    pub fn from_heights(heights: &[f64]) -> Self {
        let n = heights.len();
        let mut tree = vec![0.0; n + 1];
        for i in 1..=n {
            tree[i] += heights[i - 1];
            let parent = i + (i & i.wrapping_neg());
            if parent <= n {
                tree[parent] += tree[i];
            }
        }
        Self {
            heights: heights.to_vec(),
            tree,
        }
    }

    pub fn len(&self) -> usize {
        self.heights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    pub fn push(&mut self, height: f64) {
        self.heights.push(height);
        let n = self.heights.len();
        let lowbit = n & n.wrapping_neg();
        let mut sum = height;
        let mut step = 1usize;
        while step < lowbit {
            sum += self.tree[n - step];
            step <<= 1;
        }
        self.tree.push(sum);
    }

    pub fn update_to(&mut self, idx: usize, new_height: f64) -> f64 {
        let delta = new_height - self.heights[idx];
        self.heights[idx] = new_height;
        let mut i = idx + 1;
        let n = self.heights.len();
        while i <= n {
            self.tree[i] += delta;
            i += i & i.wrapping_neg();
        }
        delta
    }

    pub fn height_at(&self, idx: usize) -> f64 {
        self.heights[idx]
    }

    pub fn prefix_sum(&self, count: usize) -> f64 {
        let mut i = count.min(self.heights.len());
        let mut sum = 0.0;
        while i > 0 {
            sum += self.tree[i];
            i -= i & i.wrapping_neg();
        }
        sum
    }

    pub fn total(&self) -> f64 {
        self.prefix_sum(self.heights.len())
    }

    pub fn index_at_y(&self, y: f64) -> usize {
        let n = self.heights.len();
        if n == 0 || y <= 0.0 {
            return 0;
        }
        let mut pos = 0usize;
        let mut acc = 0.0_f64;
        let mut bit = 1usize << (usize::BITS - 1 - n.leading_zeros());
        while bit > 0 {
            let next = pos + bit;
            if next <= n && acc + self.tree[next] <= y {
                pos = next;
                acc += self.tree[next];
            }
            bit >>= 1;
        }
        pos.min(n - 1)
    }
}

pub fn estimate_collapsed_height(
    char_count: usize,
    newline_count: usize,
    content_width: f64,
    avg_char_width: f64,
    line_height: f64,
    chrome_height: f64,
) -> f64 {
    let chars_per_line = (content_width / avg_char_width.max(1.0))
        .floor()
        .max(12.0) as usize;
    let wrapped_lines = char_count.div_ceil(chars_per_line).max(1);
    let est_lines = (newline_count.saturating_add(1))
        .max(wrapped_lines)
        .clamp(1, 10);
    chrome_height + (est_lines as f64) * line_height
}

pub fn needs_full_content_for_collapsed_preview(
    char_count: usize,
    preview_head: &str,
    preview_overflowed_10_lines: bool,
) -> bool {
    char_count > crate::core::db::PREVIEW_HEAD_CHARS
        && (!preview_overflowed_10_lines
            || crate::core::markdown::has_unclosed_markdown_link_or_image(preview_head))
}

pub struct LruCache<T> {
    capacity: usize,
    entries: VecDeque<(i64, Arc<T>)>,
}

impl<T> LruCache<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: VecDeque::with_capacity(capacity.min(256)),
        }
    }

    pub fn get(&mut self, id: i64) -> Option<Arc<T>> {
        let pos = self.entries.iter().position(|(k, _)| *k == id)?;
        let entry = self.entries.remove(pos)?;
        let val = Arc::clone(&entry.1);
        self.entries.push_back(entry);
        Some(val)
    }

    pub fn insert(&mut self, id: i64, val: T) -> Arc<T> {
        let arc = Arc::new(val);
        if self.capacity == 0 {
            return arc;
        }
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == id) {
            self.entries.remove(pos);
        } else if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back((id, Arc::clone(&arc)));
        arc
    }

    pub fn remove(&mut self, id: i64) {
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == id) {
            self.entries.remove(pos);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fenwick_50k_cards_prefix_and_index_lookup() {
        let heights: Vec<f64> = (0..50_000)
            .map(|i| 80.0 + ((i % 10) as f64) * 18.0)
            .collect();
        let mut tree = FenwickTree::from_heights(&heights);
        assert_eq!(tree.len(), 50_000);
        assert!(!tree.is_empty());

        let y_12345 = tree.prefix_sum(12_345);
        assert_eq!(tree.index_at_y(y_12345 + 1.0), 12_345);

        let delta = tree.update_to(12_345, 900.0);
        assert!((delta - (900.0 - heights[12_345])).abs() < 1e-6);
        assert!((tree.height_at(12_345) - 900.0).abs() < 1e-6);
        assert_eq!(tree.index_at_y(y_12345 + 850.0), 12_345);
        assert_eq!(tree.index_at_y(y_12345 + 901.0), 12_346);

        let before_total = tree.total();
        tree.push(150.0);
        assert_eq!(tree.len(), 50_001);
        assert!((tree.total() - (before_total + 150.0)).abs() < 1e-5);
        assert_eq!(tree.index_at_y(before_total + 10.0), 50_000);
        assert_eq!(tree.index_at_y(before_total + 9999.0), 50_000);
    }

    #[test]
    fn test_fenwick_empty_and_push_only() {
        let mut tree = FenwickTree::from_heights(&[]);
        assert!(tree.is_empty());
        assert_eq!(tree.index_at_y(0.0), 0);
        assert_eq!(tree.index_at_y(100.0), 0);
        assert_eq!(tree.total(), 0.0);

        for h in [10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0] {
            tree.push(h);
        }
        assert_eq!(tree.len(), 8);
        assert!((tree.total() - 360.0).abs() < 1e-9);
        assert!((tree.prefix_sum(4) - 100.0).abs() < 1e-9);
        assert_eq!(tree.index_at_y(99.9), 3);
        assert_eq!(tree.index_at_y(100.0), 4);
    }

    #[test]
    fn test_fenwick_and_preview_fallback_rules() {
        let narrow = estimate_collapsed_height(300, 0, 320.0, 9.0, 20.0, 56.0);
        let wide = estimate_collapsed_height(300, 0, 1200.0, 9.0, 20.0, 56.0);
        assert!(narrow > wide);

        assert!(needs_full_content_for_collapsed_preview(
            5000,
            "short visible text",
            false
        ));
        assert!(needs_full_content_for_collapsed_preview(
            5000,
            "prefix ![alt](https://unclosed...",
            true
        ));
        assert!(!needs_full_content_for_collapsed_preview(
            5000,
            "normal text",
            true
        ));
        assert!(!needs_full_content_for_collapsed_preview(
            1200,
            "short",
            false
        ));
    }

    #[test]
    fn test_lru_cache_eviction_and_refresh() {
        let mut cache = LruCache::new(2);
        cache.insert(1, "one".to_string());
        cache.insert(2, "two".to_string());
        // Touch 1 so 2 becomes LRU
        assert_eq!(cache.get(1).as_deref().map(String::as_str), Some("one"));
        cache.insert(3, "three".to_string());
        assert!(cache.get(2).is_none());
        assert_eq!(cache.get(1).as_deref().map(String::as_str), Some("one"));
        assert_eq!(cache.get(3).as_deref().map(String::as_str), Some("three"));

        cache.remove(1);
        assert!(cache.get(1).is_none());
        cache.clear();
        assert!(cache.get(3).is_none());
    }
}
