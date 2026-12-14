//! Software **Input Gain**, applied after the Silence Gate (`spec.md` §9).

use crate::config::InputGain;
use tracing::debug;

/// `auto` normalizes the clip peak to −1 dBFS.
pub const AUTO_TARGET_PEAK: f32 = 0.891_250_9;
/// `auto` never amplifies more than +24 dB.
pub const AUTO_MAX_FACTOR: f32 = 15.848_932;

/// Amplify `samples` in place and return the applied linear factor.
///
/// Fixed steps hard-clamp to `[-1.0, 1.0]`. `auto` peak-normalizes to
/// [`AUTO_TARGET_PEAK`], capped at [`AUTO_MAX_FACTOR`] and never below ×1.
pub fn apply_input_gain(samples: &mut [f32], gain: InputGain) -> f32 {
    let factor = match gain {
        InputGain::Off => 1.0,
        InputGain::Plus6Db => 2.0,
        InputGain::Plus12Db => 4.0,
        InputGain::Plus18Db => 8.0,
        InputGain::Auto => {
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            if peak > 0.0 {
                (AUTO_TARGET_PEAK / peak).clamp(1.0, AUTO_MAX_FACTOR)
            } else {
                AUTO_MAX_FACTOR
            }
        }
    };
    if factor == 1.0 {
        debug!("Input Gain {}: ×1", gain.as_str());
        return factor;
    }

    let mut clipped = 0usize;
    let mut peak = 0.0f32;
    for s in samples.iter_mut() {
        let amplified = *s * factor;
        peak = peak.max(amplified.abs());
        if amplified.abs() > 1.0 {
            clipped += 1;
        }
        *s = amplified.clamp(-1.0, 1.0);
    }
    debug!("Input Gain {}: ×{factor:.2}", gain.as_str());
    if clipped > 0 {
        debug!(
            "Input Gain clipped {clipped} of {} samples (peak {peak:.2} before clamping)",
            samples.len()
        );
    }
    factor
}
