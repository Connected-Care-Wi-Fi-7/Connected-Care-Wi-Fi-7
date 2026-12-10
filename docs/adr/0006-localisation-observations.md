# ADR 0006: Localisation observations in ProcessedFrame

## Status

Proposed

## Date

2026-12-09

## Context

Ellipse-and-ray mapping (#23) needs the path length and bearing of the same reflected signal from DSP (#83). ADR 0002 leaves this handoff open. Both stages share types through `cc-core`.

## Decision

We will add `reflections: Vec<ReflectionObservation>` to `ProcessedFrame` in `cc-core` (#86). All observations share the frame's `captured_at_ns` and active CSI layout.

Each observation identifies a transmit stream and an ordered pair of distinct receive chains by their zero-based indices. The `rxs` field holds the pair, and `rxs[0]` is the reference receiver. Path length is the total distance in metres from transmitter to reflector to reference receiver. DSP applies mounting orientation so the horizontal bearing points from that receiver to the reflector in floor-plan radians, measured from +x towards +y.

DSP supplies observations with a finite, positive path length, a finite bearing, and valid channel indices in the active layout. Mapping checks the indices against that layout before looking up antenna positions and skips observations with invalid indices.

## Consequences

An empty list means no usable observation was supplied. It does not establish that the room is empty. Several reflections can come from one person, so the list length is not a person count. The initial estimator can supply zero or one observation.

Existing Rust constructors must initialise the list. Older JSON frames without the field decode with an empty list. The session configuration must associate channel indices with the physical antenna geometry.

## Alternatives considered

- A single optional observation would require changing the contract again to carry multiple paths.
- A separate observation stream would require matching observations to frames by time and link.
