//! The rows that a lazy list must build.
use super::Tree;
use crate::model::{Id, Kind};

const LEAST_OVERSCAN: u64 = 4;
const MOST_OVERSCAN: u64 = 32;

impl Tree {
    /// Rows to build for a lazy list, with overscan. Also valid before the list's first commit.
    pub fn visible_rows(&self, lazy: Id, count: u64, row_height: f32) -> (u64, u64) {
        let index = self.index.get(&lazy).copied();
        let (first, end) = self.rows_in_view(index, count, f64::from(row_height));
        let overscan = ((end - first) / 2).clamp(LEAST_OVERSCAN, MOST_OVERSCAN);
        (
            first.saturating_sub(overscan),
            end.saturating_add(overscan).min(count),
        )
    }

    fn rows_in_view(&self, lazy: Option<usize>, count: u64, height: f64) -> (u64, u64) {
        if height.is_nan() || height <= 0.0 {
            return (0, count.min(1));
        }
        let (mut top, mut view) = (0.0, f64::from(self.size[1]));
        if let Some(node) = lazy.map(|index| &self.nodes[index])
            && let (Some(scroll), Some(_)) = (&node.scroll, node.placed)
        {
            view = f64::from(node.rect.h);
            top = scroll.offset[1] - f64::from(node.metrics.padding[1] + node.metrics.border);
        }
        let last_top = (count as f64 * height - view).max(0.0);
        let top = top.clamp(0.0, last_top);
        let end = (((top + view) / height).ceil() as u64).min(count);
        (((top / height) as u64).min(end), end)
    }

    /// True if a list shows rows that the last frame did not build. It asks once for each range.
    pub(super) fn needs_rows(&mut self) -> bool {
        let mut needs = false;
        for index in 1..self.nodes.len() {
            let spec = &self.nodes[index].spec;
            if spec.kind != Kind::Lazy {
                continue;
            }
            let (id, range) = (spec.id, spec.range);
            let count = range.value.max(0.0) as u64;
            let (first, end) = self.rows_in_view(Some(index), count, range.step);
            let built = first as f64 >= range.minimum && end as f64 <= range.maximum;
            if first >= end || built {
                self.asked.remove(&id);
            } else if self.asked.insert(id, (first, end)) != Some((first, end)) {
                needs = true;
            }
        }
        needs
    }
}
