//! The path of the video signals from the PC-8001 to the tube, which alters them.
//!
//! The color monitors take digital RGB signals, and the green one a composite signal, but the PC-8001 adds no color
//! subcarrier to it, so it has none of the artifacts of a color composite signal. What is left on both are the effects
//! of the cable and of the video amplifiers of the monitor, which pass a limited bandwidth.
//!
//! Sources:
//! - KG-12C: Kaga Denshi, advertisement for the KG-12C green monitor, 月刊マイコン, October 1979, p. 8.
//! - 1084P: Commodore, "1084P Service Manual" (1988), p. 2.
//! - Rise time: the relations between rise time and bandwidth of Valley and Wallman, "Vacuum Tube Amplifiers" (1948).

/// The frequency of dots in Hz.
const DOT_FREQUENCY: f32 = 4.0 * 315e6 / 88.0;

/// The video amplifiers of a monitor, whose response is taken to be a gaussian, which is that of many stages in
/// cascade, without overshoot.
#[derive(Clone, Copy)]
pub struct Amplifier {
    /// The bandwidth of the amplifiers at -3 dB, in Hz.
    bandwidth: f32,
}

impl Amplifier {
    /// The amplifier of the PC-8041. NEC does not give its bandwidth, which is taken to be that of the KG-12C, a green
    /// monitor that Kaga Denshi sold at the same time for computers that display 80 columns: 12 MHz.
    pub const PC8041: Self = Self { bandwidth: 12e6 };
    /// The amplifiers of the PC-8042 and of the PC-8043. NEC does not give their bandwidth either, which is taken to be
    /// that of the RGB amplifiers of the 1084P, a later monitor whose models display 640 dots across like the PC-8043,
    /// or fewer like the PC-8042: 15 MHz and 8 MHz at least.
    pub const PC8042: Self = Self { bandwidth: 8e6 };
    pub const PC8043: Self = Self { bandwidth: 15e6 };

    /// Returns the standard deviation of the impulse response of the amplifier, in dots. A gaussian response rises
    /// from 10% to 90% in 0.34 / bandwidth (Valley and Wallman), which is 2.563 standard deviations.
    pub fn sigma(&self) -> f32 {
        let rise_time = 0.34 / self.bandwidth;
        rise_time / (2.0 * 1.2816) * DOT_FREQUENCY
    }
}

/// The noise of the signal, whose standard deviation is a fraction of the difference between black and white. No
/// document gives it for these monitors, and it is chosen as a signal-to-noise ratio of 40 dB.
pub const NOISE: f32 = 0.01;

/// A reflection of the signal on the cable to the monitor, which shows as a faint copy of the picture on its right. It
/// comes back after twice the length of the cable, which is taken to be 2 m, at 66% of the speed of light, which is
/// that of a coaxial cable with polyethylene. Its level depends on how well the impedances of the cable and of both
/// ends match, which no document gives. It is chosen as 10%.
#[derive(Clone, Copy)]
pub struct Reflection {
    /// The delay of the reflection, in dots.
    pub delay: f32,
    /// Its level, relative to that of the signal.
    pub level: f32,
}

impl Default for Reflection {
    fn default() -> Self {
        const LENGTH: f32 = 2.0;
        const SPEED: f32 = 0.66 * 299_792_458.0;
        Self { delay: 2.0 * LENGTH / SPEED * DOT_FREQUENCY, level: 0.1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gaussian response rises from 10% to 90% in 0.34 / bandwidth.
    #[test]
    fn amplifiers() {
        for amplifier in [Amplifier::PC8041, Amplifier::PC8042, Amplifier::PC8043] {
            let rise_time = 2.0 * 1.2816 * amplifier.sigma() / DOT_FREQUENCY;
            assert!((rise_time * amplifier.bandwidth - 0.34).abs() < 1e-6, "{rise_time}");
        }
        // The amplifiers of the PC-8043 spread the edges of dots by an eighth of a dot.
        assert!((Amplifier::PC8043.sigma() - 0.1266).abs() < 1e-4, "{}", Amplifier::PC8043.sigma());
    }

    /// A reflection on 2 m of cable comes back after 20 ns, which is less than a third of a dot.
    #[test]
    fn reflection() {
        let reflection = Reflection::default();
        assert!((reflection.delay / DOT_FREQUENCY - 20.2e-9).abs() < 0.1e-9);
        assert!((reflection.delay - 0.289).abs() < 1e-3, "{}", reflection.delay);
    }
}
