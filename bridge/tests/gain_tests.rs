use ptt_bridge::config::InputGain;
use ptt_bridge::gain::{apply_input_gain, AUTO_MAX_FACTOR, AUTO_TARGET_PEAK};

fn sine(peak: f32, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| peak * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin())
        .collect()
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn fixed_steps_multiply_each_sample() {
    for (gain, factor) in [
        (InputGain::Off, 1.0),
        (InputGain::Plus6Db, 2.0),
        (InputGain::Plus12Db, 4.0),
        (InputGain::Plus18Db, 8.0),
    ] {
        let original = vec![0.01, -0.02, 0.05, 0.0];
        let mut samples = original.clone();
        assert_eq!(apply_input_gain(&mut samples, gain), factor, "{gain:?}");
        for (out, inp) in samples.iter().zip(&original) {
            assert!(close(*out, inp * factor), "{gain:?}: {out} vs {inp}");
        }
    }
}

#[test]
fn fixed_steps_hard_clamp_to_full_scale() {
    let mut samples = vec![0.2, -0.2, 0.5, -0.05];
    apply_input_gain(&mut samples, InputGain::Plus18Db);
    assert_eq!(samples, vec![1.0, -1.0, 1.0, -0.4]);
}

#[test]
fn auto_normalizes_a_quiet_clip_to_minus_one_dbfs() {
    let mut samples = sine(0.1, 1_600);
    let factor = apply_input_gain(&mut samples, InputGain::Auto);
    assert!(
        close(peak(&samples), AUTO_TARGET_PEAK),
        "{}",
        peak(&samples)
    );
    assert!(close(factor, AUTO_TARGET_PEAK / 0.1), "{factor}");
}

#[test]
fn auto_is_capped_at_plus_24_db_on_near_silent_input() {
    let mut samples = sine(0.001, 1_600);
    let factor = apply_input_gain(&mut samples, InputGain::Auto);
    assert!(close(factor, AUTO_MAX_FACTOR), "{factor}");
    assert!(close(peak(&samples), 0.001 * AUTO_MAX_FACTOR));

    let mut zeros = vec![0.0; 100];
    assert!(close(
        apply_input_gain(&mut zeros, InputGain::Auto),
        AUTO_MAX_FACTOR
    ));
    assert!(zeros.iter().all(|s| *s == 0.0));
}

#[test]
fn auto_never_attenuates_a_hot_clip() {
    let original = sine(0.98, 1_600);
    let mut samples = original.clone();
    assert_eq!(apply_input_gain(&mut samples, InputGain::Auto), 1.0);
    assert_eq!(samples, original);
}

#[test]
fn auto_constants_match_the_spec() {
    assert!(close(AUTO_TARGET_PEAK, 0.891_25));
    assert!(close(AUTO_MAX_FACTOR, 15.848_93));
}
