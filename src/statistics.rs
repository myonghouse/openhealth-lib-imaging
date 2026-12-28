use serde_json::{json, Value};

#[derive(Default)]
pub(crate) struct Stats {
    pub(crate) n: usize,
    sum: f64,
    min: f32,
    max: f32,
    squares: f64,
    bins: [usize; 7],
}
impl Stats {
    pub(crate) fn add(&mut self, v: f32) {
        if self.n == 0 {
            self.min = v;
            self.max = v;
        }
        self.n += 1;
        self.sum += v as f64;
        self.squares += (v as f64).powi(2);
        self.min = self.min.min(v);
        self.max = self.max.max(v);
        self.bins[[-1000., -500., -100., 100., 300., 1000.].partition_point(|x| *x <= v)] += 1;
    }
    pub(crate) fn moments(&self) -> (f64, f64) {
        if self.n == 0 {
            return (0., 0.);
        }
        let mean = self.sum / self.n as f64;
        let variance = self.squares / self.n as f64 - mean * mean;
        (mean, variance.max(0.).sqrt())
    }
    pub(crate) fn result(&self) -> Value {
        let (mean, sd) = self.moments();
        json!({"count":self.n,"min":self.min,"max":self.max,"mean":mean,"sd":sd,"bins":self.bins})
    }
}

#[test]
fn empty_and_populated_regions_have_finite_moments() {
    let mut region = Stats::default();
    assert_eq!(region.moments(), (0., 0.));
    region.add(-2.);
    region.add(4.);
    assert_eq!(region.moments(), (1., 3.));
    assert_eq!(region.result()["sd"], 3.);
}
