//! Prefer the requested centre, then expand clockwise on a grid. Each row
//! uses one word of occupancy bits. Large graphs are traversed just once.
use super::{Board, DocumentError, Node, document};

const GAP: f64 = 28.;
const RADIUS: usize = 20;
const SIDE: usize = 2 * RADIUS + 1;

fn axis(start: f64, step: f64) -> [f64; SIDE] {
    std::array::from_fn(|i| start + step * (i as f64 - RADIUS as f64))
}

impl Board {
    pub(super) fn place_card(&self, n: &mut Node) -> Result<(), DocumentError> {
        let error = DocumentError::Geometry(self.nodes.len());
        if !document::valid_position(n.x, n.y) {
            return Err(error);
        }
        let (dx, dy) = (n.w + GAP, n.h + GAP);
        let xs = axis(n.x, dx);
        let ys = axis(n.y, dy);
        let mut blocked = [0_u64; SIDE];
        let mut below = n.y;
        for (_, obstacle) in self.visible_nodes() {
            let right = obstacle.x + obstacle.w + GAP;
            let bottom = obstacle.y + obstacle.h + GAP;
            below = below.max(bottom);
            let lo = xs.partition_point(|&x| x + dx <= obstacle.x);
            let hi = xs.partition_point(|&x| x < right);
            if lo >= hi {
                continue;
            }
            let mask = (1_u64 << hi) - (1_u64 << lo);
            let top = ys.partition_point(|&y| y + dy <= obstacle.y);
            let end = ys.partition_point(|&y| y < bottom);
            for row in &mut blocked[top..end] {
                *row |= mask
            }
        }
        let mut take = |x: usize, y: usize| {
            if blocked[y] & (1_u64 << x) != 0 || !document::valid_position(xs[x], ys[y]) {
                return false;
            }
            n.x = xs[x];
            n.y = ys[y];
            true
        };
        if take(RADIUS, RADIUS) {
            return Ok(());
        }
        for r in 1..=RADIUS {
            let (lo, hi) = (RADIUS - r, RADIUS + r);
            if (lo..=hi).any(|x| take(x, lo))
                || (lo + 1..=hi).any(|y| take(hi, y))
                || (lo..hi).rev().any(|x| take(x, hi))
                || (lo + 1..hi).rev().any(|y| take(lo, y))
            {
                return Ok(());
            }
        }
        if !document::valid_position(n.x, below) {
            return Err(error);
        }
        n.y = below;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    #[test]
    fn preserves_free_drop_centres_and_prioritises_the_top_left_corner() {
        let mut b = Board::blank();
        b.try_insert_at(Kind::Image, [11., 35.]).unwrap();
        assert_eq!(b.current().unwrap().center(), [11., 35.]);
        b.try_insert_at(Kind::Image, [11., 35.]).unwrap();
        assert_eq!(
            b.current().unwrap().center(),
            [11. - 224. - GAP, 35. - 186. - GAP]
        );
        let count = b.counts();
        assert!(b.try_insert_at(Kind::Image, [f64::NAN, 1.]).is_err());
        assert_eq!(b.counts(), count);
        assert!(b.history(false));
        b.try_insert_at(Kind::Prompt, [11. - 224. - GAP, 35.])
            .unwrap();
        assert_eq!(b.current().unwrap().center(), [11. - 224. - GAP, 35.]);
    }

    #[test]
    fn full_grid_falls_below_the_largest_obstacle_and_ignores_deleted_cards() {
        let mut b = Board::blank();
        b.nodes.push(Node::new(
            -20_000.,
            -20_000.,
            40_000.,
            40_000.,
            "wide",
            Kind::Image,
            0,
        ));
        b.try_insert_at(Kind::Image, [0., 0.]).unwrap();
        assert_eq!(b.current().unwrap().y, 20_000. + GAP);
        b.nodes[0].hidden = true;
        b.try_insert_at(Kind::Image, [0., 0.]).unwrap();
        assert_eq!(b.current().unwrap().center(), [0., 0.]);
    }

    #[test]
    fn indexed_search_matches_the_direct_overlap_rule() {
        let mut b = Board::blank();
        let mut seed = 7_u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as f64 / u32::MAX as f64
        };
        for i in 0..350 {
            b.nodes.push(Node::new(
                (random() - 0.5) * 5000.,
                (random() - 0.5) * 5000.,
                50. + 400. * random(),
                30. + 300. * random(),
                "fixture",
                Kind::Image,
                i % 3,
            ));
        }
        for _ in 0..100 {
            let mut n = Node::new(
                (random() - 0.5) * 5000.,
                (random() - 0.5) * 5000.,
                224.,
                148.,
                "new",
                Kind::Prompt,
                0,
            );
            b.place_card(&mut n).unwrap();
            assert!(!b.visible_nodes().any(|(_, v)| n.x < v.x + v.w + GAP
                && v.x < n.x + n.w + GAP
                && n.y < v.y + v.h + GAP
                && v.y < n.y + n.h + GAP));
        }
    }
}
