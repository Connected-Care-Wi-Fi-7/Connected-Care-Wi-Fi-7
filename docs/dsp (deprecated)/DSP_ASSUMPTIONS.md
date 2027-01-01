# Reflection estimates and mounting geometry

See the [editable derivation](FEATURE_EXTRACTION_MATHS.md) for the equations
used by the two fits and the conversion to metres and radians.

## When to use the bearing

Mount RX 0 and RX 1 horizontally, at the expected height of the reflecting point. Measure
`orientation_rad` from floor-plan +x towards +y along RX 0 → RX 1. Looking along that
axis, set `side` to the half-plane containing the room. Reversing the pair changes both
the orientation and the side. Two antennas alone cannot distinguish mirror directions.

The estimator uses TX 0 and assumes a stationary, phase-calibrated pair and one dominant
moving reflection. The difference in phase across the pair measures the projection of
the incoming direction along the antenna axis. For a wave that is approximately planar
across the pair, this projection is `cos(elevation) × cos(horizontal angle to the axis)`.
The estimator assumes zero elevation when converting it to a bearing in floor-plan
radians. Changing the mounting orientation rotates the bearing but cannot remove
elevation bias. A raised pair can pass every consistency check and still give a biased
bearing. A second independent direction measurement or a height constraint would be
needed to disambiguate elevation.

The phase slope across frequencies measures propagation delay to the pair midpoint.
DSP adjusts for half the antenna spacing along the measured direction to report the
total TX 0 → reflector → RX 0 distance in metres. This includes vertical travel.
Use the physical TX 0 to RX 0 separation for `direct_m`. A floor-plan ellipse using
the reported distance assumes **both** path segments lie in the floor plane, so TX
height matters for Mapping even when the RX pair is level with the reflector.

## Which captures and tones contribute

The short fit uses three raw captures. If the movement or spatial fit fails, the
Doppler fit can use 17 captures to estimate one shared rate of phase change.
Within each window, capture times must increase and the longest and shortest
intervals may differ by at most 1 ns. This allows integer rounding at rates such as
30 Hz. The output keeps the latest capture timestamp.

Each fit uses only tones present on both receive chains throughout its own window.
It keeps their original frequencies and requires at least three. For every remaining
adjacent pair, the frequency gap multiplied by `max_path_m` must be less than half
the speed of light. Otherwise the phase can wrap by half a turn or more between
measurements. A percentage of missing tones alone cannot detect that ambiguity.
Available tones must still agree on motion, path length and direction. Failure leaves
the reflection list empty. Motion features remain available independently.

## Hardware limitations

- The 1 ns interval spread covers simulator rounding. Microsecond or millisecond
  capture jitter can suppress both fits. The Doppler basis uses sample indices,
  so widening the threshold alone would still treat uneven samples as uniform.
  A hardware version should evaluate the wave at the measured capture times and
  validate the short fit separately.
- The estimator rejects spacing at or above half the shortest wavelength
  (about 2.5 cm at 6 GHz). A wider antenna mount can give the same wrapped
  phase difference for multiple directions. Check physical spacing before use.
- Both fits rely on raw phase. Packet timing offsets can change the slope across
  tones, and carrier frequency offsets can mimic movement across packets. The
  simulator does not model these offsets. Validate calibration and synchronisation
  before interpreting hardware observations.

## Simulator-verified results

Run `cargo test -p cc-dsp --test feature_extraction -- --nocapture --test-threads=1`.
The four-second walk includes both endpoints. TX and RX are at the walker's midpoint
height of 0.875 m. The gap runs omit one of eight tones on RX 1 and alternate between
4,999,999 ns and 5,000,000 ns intervals. Errors below are the 90th percentile among
reported observations with the room on the left.

| Walk | Observations | Path error (m) | Bearing error (rad) |
| --- | ---: | ---: | ---: |
| Clean | 788/801 | 0.000451 | 0.007947 |
| Clean with gaps | 788/801 | 0.000451 | 0.007947 |
| Noisy | 646/801 | 0.352384 | 0.044740 |
| Noisy with gaps | 646/801 | 0.420585 | 0.046057 |

The raised-antenna test moves TX and RX one metre above the reflecting point.
At 10 ms the estimated path is within 5 cm of the 3D distance while the bearing
differs from the horizontal direction by over 0.1 rad. This fixture demonstrates
the limitation of the two-antenna model. It does not establish hardware accuracy.
