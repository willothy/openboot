//! Time is in seconds as `f32`; only a handful of scalars are animated per frame.

/// A critically damped spring, integrated analytically so any `dt` is stable.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    omega: f32,
}

impl Spring {
    /// `omega` is the angular frequency; settling takes roughly `5 / omega` seconds.
    pub const fn new(value: f32, omega: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            omega,
        }
    }

    pub fn set(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Jumps to the target.
    pub fn finish(&mut self) {
        self.snap(self.target);
    }

    pub fn step(&mut self, dt: f32) {
        if self.settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return;
        }
        let w = self.omega;
        let c1 = self.value - self.target;
        let c2 = self.velocity + w * c1;
        let e = libm::expf(-w * dt);
        self.value = self.target + (c1 + c2 * dt) * e;
        self.velocity = (c2 - w * (c1 + c2 * dt)) * e;
    }

    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 0.002 && self.velocity.abs() < 0.01
    }
}

pub fn clamp01(t: f32) -> f32 {
    t.clamp(0.0, 1.0)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - clamp01(t);
    1.0 - u * u * u
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = clamp01(t);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - u * u * u / 2.0
    }
}

pub fn ease_out_back(t: f32) -> f32 {
    let t = clamp01(t);
    let c1 = 1.4;
    let c3 = c1 + 1.0;
    let u = t - 1.0;
    1.0 + c3 * u * u * u + c1 * u * u
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Progress of an interval starting at `start` lasting `dur`, clamped to 0..=1.
pub fn progress(now: f32, start: f32, dur: f32) -> f32 {
    if dur <= 0.0 {
        1.0
    } else {
        clamp01((now - start) / dur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_without_overshoot() {
        let mut s = Spring::new(0.0, 20.0);
        s.set(1.0);
        let mut max: f32 = 0.0;
        for _ in 0..200 {
            s.step(1.0 / 60.0);
            max = max.max(s.value);
        }
        assert!((s.value - 1.0).abs() < 1e-3);
        assert!(max <= 1.0 + 1e-4);
    }

    #[test]
    fn spring_large_dt_is_stable() {
        let mut s = Spring::new(0.0, 30.0);
        s.set(100.0);
        s.step(5.0);
        assert!((s.value - 100.0).abs() < 1.0);
    }
}
