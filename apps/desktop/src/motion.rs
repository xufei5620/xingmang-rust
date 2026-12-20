//! Identical camera/drag traces for the in-window test and the readback test.
use crate::board::{Board, View};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Pan,
    Drag,
    Zoom,
    Fit,
}
pub const CASES: [Gesture; 4] = [Gesture::Pan, Gesture::Drag, Gesture::Zoom, Gesture::Fit];
pub const WARM: usize = 10;
pub const FRAMES: usize = 60;
impl Gesture {
    #[cfg(feature = "ui-tests")]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Pan => "pan",
            Self::Drag => "drag",
            Self::Zoom => "zoom",
            Self::Fit => "overview",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Pan => "局部平移",
            Self::Drag => "节点拖动",
            Self::Zoom => "滚轮缩放",
            Self::Fit => "全图浏览",
        }
    }
}
#[derive(Clone, Copy)]
pub struct Trace {
    home: View,
    fit: View,
    id: usize,
    pos: [f64; 2],
}
impl Trace {
    pub fn setup(b: &mut Board) -> Self {
        b.fit();
        let fit = b.view;
        b.detail();
        let id = b.selection.expect("fixture has a selection");
        let n = &b.nodes[id];
        Self {
            home: b.view,
            fit,
            id,
            pos: [n.x, n.y],
        }
    }
    pub fn step(&self, b: &mut Board, case: Gesture, tick: usize) {
        let t = std::f64::consts::TAU * tick as f64 / FRAMES as f64;
        b.snap_fit = false;
        let mut v = self.home;
        let [mut x, mut y] = self.pos;
        match case {
            Gesture::Pan => {
                v.x += v.width * 0.14 * t.sin();
                v.y += v.height * 0.11 * (t * 2.).sin();
            }
            Gesture::Drag => {
                x += 95. * t.sin();
                y += 70. * (t * 2.).sin();
            }
            Gesture::Zoom => {
                v.zoom_to(
                    [v.width as f32 * 0.54, v.height as f32 * 0.44],
                    1. + 0.44 * t.sin(),
                );
            }
            Gesture::Fit => {
                v = self.fit;
                v.z *= 0.94 + 0.05 * t.cos();
                v.x += t.sin() * 12. / v.z;
                v.y += (2. * t).sin() * 8. / v.z;
            }
        }
        b.view = v;
        if b.nodes[self.id].x != x || b.nodes[self.id].y != y {
            b.nodes[self.id].x = x;
            b.nodes[self.id].y = y;
            b.changed();
        }
    }
}
pub fn pct(times: &[f64], p: usize) -> f64 {
    if times.is_empty() {
        return 0.;
    }
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[(times.len() * p.clamp(1, 100)).div_ceil(100) - 1]
}
pub struct Live {
    pub previous: Board,
    pub scenario: usize,
    pub i: usize,
    pub trace: Trace,
    pub last: Option<Instant>,
    pub series: [Vec<f64>; 4],
    pub epoch: u64,
    pub size: (f64, f64),
}
impl Live {
    pub fn begin(b: &mut Board, epoch: u64) -> Self {
        let mut sample = Board::new(b.scale);
        let size = (b.view.width, b.view.height);
        sample.resize(size.0 as f32, size.1 as f32);
        let trace = Trace::setup(&mut sample);
        let previous = std::mem::replace(b, sample);
        Self {
            previous,
            scenario: 0,
            i: 0,
            trace,
            last: None,
            series: std::array::from_fn(|_| Vec::with_capacity(FRAMES)),
            epoch,
            size,
        }
    }
    pub fn advance(&mut self, b: &mut Board, now: Instant) -> bool {
        if let Some(start) = self.last {
            if self.i > WARM {
                self.series[self.scenario].push(now.duration_since(start).as_secs_f64() * 1000.);
            }
            if self.i == FRAMES + WARM {
                self.i = 0;
                self.scenario += 1;
                if self.scenario == CASES.len() {
                    return true;
                }
            }
        }
        self.trace.step(b, CASES[self.scenario], self.i);
        self.i += 1;
        self.last = Some(now);
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_user_edits_and_count_intervals() {
        let mut b = Board::new(0);
        b.update_selected(|n| n.name = "临时编辑".into());
        let mut live = Live::begin(&mut b, 1);
        let start = Instant::now();
        for i in 0..500 {
            if live.advance(&mut b, start + std::time::Duration::from_millis(10 * i)) {
                break;
            }
        }
        for v in &live.series {
            assert_eq!(v.len(), 60);
            assert_eq!(pct(v, 95), 10.)
        }
        assert_eq!(live.previous.current().unwrap().name, "临时编辑");
        assert!(live.previous.can_undo())
    }
    #[test]
    fn quantile_and_camera_isolation() {
        assert_eq!(pct(&[1., 2., 3., 12.], 95), 12.);
        let mut b = Board::new(3);
        let t = Trace::setup(&mut b);
        t.step(&mut b, Gesture::Fit, 19);
        assert!(b.view.overview());
        t.step(&mut b, Gesture::Drag, 19);
        assert!(!b.view.overview());
        let old = b.current().unwrap().x;
        t.step(&mut b, Gesture::Pan, 1);
        assert_ne!(old, b.current().unwrap().x);
    }
}
