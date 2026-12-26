//! The path of the video signals from the PC-8001 to the tube, which alters them.
//!
//! The color monitors take digital RGB signals, and the green one a composite signal, but the PC-8001 adds no color
//! subcarrier to it, so it has none of the artifacts of a color composite signal. What is left on both is the effect of
//! the video amplifiers of the monitor, which pass a limited bandwidth.
//!
//! The reflections of the signals on the cable cannot be seen. The color monitors take signals at TTL levels (月刊ASCII,
//! October 1980, p. 23), which TTL gates restore at the inputs of the JC-1203DHE (p. 9, see [`super`]). NEC has the
//! input of the PC-8041 set to 75 Ω for the PC-8001, the impedance of a video cable, so that it does not reflect the
//! signal ("PC-8001B Micro Computer User's Manual", 1981, p. 7).
//!
//! Sources:
//! - 1084P: Commodore, "1084P Service Manual" (1988), p. 2, which gives the bandwidth of its RGB amplifiers and their
//!   overshoot, "Overshoot/Undershoot 5% max.".

/// The frequency of dots in Hz.
const DOT_FREQUENCY: f32 = 4.0 * 315e6 / 88.0;

/// The video amplifiers of a monitor, whose response is taken to be that of a second-order system, which rises past
/// the level of a step and rings around it before it settles. The 1084P overshoots by 5% at most, which is taken for
/// the amplifiers of all of these monitors, and gives the damping ratio of the system.
#[derive(Clone, Copy)]
pub struct Amplifier {
    /// The bandwidth of the amplifiers at -3 dB, in Hz.
    bandwidth: f32,
}

impl Amplifier {
    /// The amplifier of the PC-8041, whose response is within 3 dB up to 20 MHz (JB-1201M, see [`super`]).
    pub const PC8041: Self = Self { bandwidth: 20e6 };
    /// The amplifiers of the PC-8042 and of the PC-8043. NEC does not give their bandwidth, which is taken to be that
    /// of the RGB amplifiers of the 1084P, a later monitor whose models display 640 dots across like the PC-8043, or
    /// fewer like the PC-8042: 15 MHz and 8 MHz at least.
    pub const PC8042: Self = Self { bandwidth: 8e6 };
    pub const PC8043: Self = Self { bandwidth: 15e6 };

    /// The overshoot of the response to a step, as a fraction of the step.
    const OVERSHOOT: f32 = 0.05;

    /// Returns the damping ratio of the system, which overshoots by `exp(-π ζ / √(1 - ζ²))`.
    pub fn damping(&self) -> f32 {
        let log = Self::OVERSHOOT.ln();
        -log / (std::f32::consts::PI.powi(2) + log * log).sqrt()
    }

    /// Returns the natural frequency of the system, in radians per dot. The gain of a second-order system falls by 3 dB
    /// at `ωn √(1 - 2ζ² + √(4ζ⁴ - 4ζ² + 2))`.
    pub fn natural_frequency(&self) -> f32 {
        let zeta2 = self.damping().powi(2);
        let ratio = (1.0 - 2.0 * zeta2 + (4.0 * zeta2 * zeta2 - 4.0 * zeta2 + 2.0).sqrt()).sqrt();
        2.0 * std::f32::consts::PI * self.bandwidth / ratio / DOT_FREQUENCY
    }

    /// Returns the response to a step at time 0 at a time in dots, as the shader computes it.
    #[cfg(test)]
    fn step(&self, time: f32) -> f32 {
        if time <= 0.0 {
            return 0.0;
        }
        let (zeta, omega) = (self.damping(), self.natural_frequency());
        let damped = omega * (1.0 - zeta * zeta).sqrt();
        1.0 - (-zeta * omega * time).exp()
            * ((damped * time).cos() + zeta / (1.0 - zeta * zeta).sqrt() * (damped * time).sin())
    }
}

/// The noise of the signal, whose standard deviation is a fraction of the difference between black and white. No
/// document gives it for these monitors, and it is chosen as a signal-to-noise ratio of 40 dB.
pub const NOISE: f32 = 0.01;

#[cfg(test)]
mod tests {
    use super::*;

    /// The response to a step overshoots by 5%, and the gain falls by 3 dB at the bandwidth.
    #[test]
    fn amplifiers() {
        for amplifier in [Amplifier::PC8041, Amplifier::PC8042, Amplifier::PC8043] {
            let peak =
                (1..4000).map(|step| amplifier.step(step as f32 * 0.001)).fold(0.0, f32::max);
            assert!((peak - 1.05).abs() < 1e-3, "{peak}");

            let (zeta, omega) = (amplifier.damping(), amplifier.natural_frequency());
            let frequency = 2.0 * std::f32::consts::PI * amplifier.bandwidth / DOT_FREQUENCY;
            let gain = omega * omega
                / ((omega * omega - frequency * frequency).powi(2)
                    + (2.0 * zeta * omega * frequency).powi(2))
                .sqrt();
            assert!((gain - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4, "{gain}");
        }
        assert!(
            (Amplifier::PC8043.damping() - 0.690).abs() < 1e-3,
            "{}",
            Amplifier::PC8043.damping()
        );
    }
}
