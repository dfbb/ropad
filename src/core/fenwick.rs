use std::sync::Arc;

pub struct FenwickTree;

impl FenwickTree {
    pub fn from_heights(_heights: &[f64]) -> Self { Self }
    pub fn len(&self) -> usize { 0 }
    pub fn is_empty(&self) -> bool { true }
    pub fn push(&mut self, _height: f64) {}
    pub fn update_to(&mut self, _idx: usize, _new_height: f64) -> f64 { 0.0 }
    pub fn height_at(&self, _idx: usize) -> f64 { 0.0 }
    pub fn prefix_sum(&self, _count: usize) -> f64 { 0.0 }
    pub fn total(&self) -> f64 { 0.0 }
    pub fn index_at_y(&self, _y: f64) -> usize { 0 }
}

pub fn estimate_collapsed_height(
    _char_count: usize,
    _newline_count: usize,
    _content_width: f64,
    _avg_char_width: f64,
    _line_height: f64,
    _chrome_height: f64,
) -> f64 {
    0.0
}

pub fn needs_full_content_for_collapsed_preview(
    _char_count: usize,
    _preview_head: &str,
    _preview_overflowed_10_lines: bool,
) -> bool {
    false
}

pub struct LruCache<T>(std::marker::PhantomData<T>);

impl<T> LruCache<T> {
    pub fn new(_capacity: usize) -> Self { Self(std::marker::PhantomData) }
    pub fn get(&mut self, _id: i64) -> Option<Arc<T>> { None }
    pub fn insert(&mut self, _id: i64, val: T) -> Arc<T> { Arc::new(val) }
    pub fn remove(&mut self, _id: i64) {}
    pub fn clear(&mut self) {}
}
