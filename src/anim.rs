/// A critically damped spring: it reaches the target as fast as possible
/// without overshooting, and can be redirected at any point.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub pos: f32,
    vel: f32,
    target: f32,
}

/// Stiffness that settles to within 2% of the distance in about 200 ms.
const OMEGA: f32 = 29.0;

impl Spring {
    pub fn at(pos: f32) -> Self {
        Spring { pos, vel: 0.0, target: pos }
    }

    pub fn aim(&mut self, target: f32) {
        self.target = target;
    }

    pub fn jump(&mut self, pos: f32) {
        *self = Spring::at(pos);
    }

    pub fn finish(&mut self) {
        self.jump(self.target);
    }

    /// Exact solution for a step of `dt` seconds, so it is stable at any rate.
    pub fn step(&mut self, dt: f32) {
        let x = self.pos - self.target;
        let c = self.vel + OMEGA * x;
        let decay = (-OMEGA * dt).exp();
        self.pos = self.target + (x + c * dt) * decay;
        self.vel = (self.vel - c * OMEGA * dt) * decay;
        if (self.pos - self.target).abs() < 0.4 && self.vel.abs() < 10.0 {
            self.finish();
        }
    }

    pub fn settled(&self) -> bool {
        self.pos == self.target && self.vel == 0.0
    }

    pub fn px(&self) -> i32 {
        self.pos.round() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(rate: f32) -> (f32, f32) {
        let mut s = Spring::at(0.0);
        s.aim(400.0);
        let (mut time, mut peak) = (0.0, 0.0f32);
        while !s.settled() {
            s.step(1.0 / rate);
            time += 1.0 / rate;
            peak = peak.max(s.pos);
            assert!(time < 2.0, "never settles");
        }
        (time, peak)
    }

    #[test]
    fn settles_quickly_without_overshoot_at_any_refresh_rate() {
        for rate in [20.0, 60.0, 165.0] {
            let (time, peak) = run(rate);
            assert!(time < 0.4, "{time} s at {rate} Hz");
            assert!(peak <= 400.0, "overshoot to {peak} at {rate} Hz");
        }
    }

    #[test]
    fn is_mostly_there_after_200_ms() {
        let mut s = Spring::at(0.0);
        s.aim(100.0);
        for _ in 0..33 {
            s.step(1.0 / 165.0);
        }
        assert!(s.pos > 97.0, "{}", s.pos);
    }

    #[test]
    fn can_be_redirected_midway() {
        let mut s = Spring::at(0.0);
        s.aim(100.0);
        s.step(0.05);
        let before = s.pos;
        s.aim(0.0);
        s.step(0.001);
        assert!((s.pos - before).abs() < 5.0, "position must stay continuous");
        for _ in 0..200 {
            s.step(0.005);
        }
        assert!(s.settled() && s.pos == 0.0);
    }
}
