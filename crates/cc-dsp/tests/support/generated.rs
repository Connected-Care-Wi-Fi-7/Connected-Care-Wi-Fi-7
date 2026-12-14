use super::*;
use propositions::*;
use std::collections::VecDeque;

/// runs 100 captures through each of 10 pipelines with different seed ranges
/// checks the propositions after each stage, then checks the output and session after finish()
#[test]
fn generated_pipelines_satisfy_propositions() {
    let layout = synthetic_layout(10, 10, 30);
    // Capacity, Hampel window and threshold, Haar levels and thresholds, background rate.
    let sessions: [Settings; 10] = [
        (16, 5, 3., 2, 0.1, 0.1, 0.1),
        (16, 5, 3., 2, 0.1, 0.1, 0.1),
        (0, 5, 3., 2, 0.1, 0.1, 0.1),
        (1, 5, 3., 2, 0.1, 0.1, 0.1),
        (4, 4, 0., 2, 0.1, 0.1, 0.5),
        (5, 3, 2., 2, 0.1, 0.1, 0.25),
        (4, 5, 3., 0, 0.1, 0.1, 0.),
        (4, 5, 3., 1, 0., 0.1, 1.),
        (4, 5, 3., 2, 0.1, 0., 0.1),
        (16, 5, 3., 2, 0.1, 0.1, 0.1),
    ];
    for (stream, config) in sessions.into_iter().enumerate() {
        let (capacity, window, limit, levels, amp, phase, rate) = config;
        let mut pipeline = Pipeline::new(
            &layout,
            SessionConfig {
                history_length: capacity,
                hampel_window: window,
                hampel_threshold: limit,
                wavelet_levels: levels,
                amplitude_threshold: amp,
                phase_threshold: phase,
                background_rate: rate,
            },
        )
        .unwrap();
        let mut history = VecDeque::new();
        for (n, (capture, input)) in captures(&layout, stream).enumerate() {
            let seed = capture.captured_at_ns;
            let background = pipeline.session().background().amplitudes().to_vec();
            let mut snapshots = vec![input];
            pipeline.start_frame(capture).unwrap();
            for expected in ORDER {
                let (stage, frame) = pipeline.next_stage().unwrap().unwrap();
                assert_eq!(stage, expected);
                let current = frame.clone();
                let ctx = Context {
                    input: snapshots.last().unwrap(),
                    session: pipeline.session(),
                    history: &history,
                    background: &background,
                    settings: config,
                };
                macro_rules! check {
                    ($($prop:ident),+) => { $(assert!($prop(current.clone(), &ctx),
                        "{} failed at {stage:?}, stream {stream}, capture {n}, seed {seed}, settings {config:?}", stringify!($prop));)+ };
                }
                check!(
                    preserves_structure,
                    preserves_missing,
                    preserves_finite_values,
                    preserves_committed_state
                );
                match stage {
                    Stage::SubcarrierUnwrap => {
                        check!(
                            preserves_amplitude,
                            preserves_phase_modulo_tau,
                            anchors_first_tone,
                            preserves_half_turn,
                            no_jump_more_than_pi_rad_between_neighbouring_subcarriers_on_same_frame
                        );
                    }
                    Stage::TemporalUnwrap => {
                        check!(
                            preserves_amplitude,
                            preserves_phase_modulo_tau,
                            preserves_unanchored_links,
                            inherits_neighbour_shift,
                            no_jump_more_than_pi_rad_between_same_subcarriers_on_neighbouring_frames
                        );
                    }
                    Stage::PhaseResiduals => {
                        check!(
                            preserves_amplitude,
                            removes_offset,
                            removes_slope,
                            removes_only_a_line,
                            preserves_underdetermined_links
                        );
                    }
                    Stage::Hampel => {
                        check!(
                            no_spike_more_than_threshold_mads_above_or_below_window_median,
                            replaces_only_outliers,
                            preserves_short_windows
                        );
                    }
                    Stage::Wavelet => {
                        check!(bypasses_inactive_channels, preserves_constants);
                        if n == 15 && capacity >= 15 && levels == 2 && amp == 0.1 {
                            check!(reduces_known_noise);
                        }
                    }
                    Stage::Background => {
                        check!(
                            preserves_phase,
                            seeds_first_observation,
                            subtracts_previous_background
                        );
                    }
                }
                snapshots.push(current);
            }
            assert!(pipeline.next_stage().unwrap().is_none());
            assert!(pipeline.next_stage().unwrap().is_none());
            let output = pipeline.finish().unwrap();

            let ctx = Context {
                input: &snapshots[5],
                session: pipeline.session(),
                history: &history,
                background: &background,
                settings: config,
            };
            assert!(
                adapts_once_on_commit(snapshots[6].clone(), &ctx),
                "seed {seed}"
            );
            assert!(
                preserves_output(snapshots[6].clone(), &ctx, &output),
                "seed {seed}"
            );
            history.push_back(snapshots);
            if history.len() > capacity {
                history.pop_front();
            }
            assert!(
                matches_history(pipeline.session(), &history, capacity),
                "seed {seed}"
            );
        }
    }
}
