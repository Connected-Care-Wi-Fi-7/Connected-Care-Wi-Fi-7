# ADR 0007: Motion features and paired measurements from separate DSP stages

## Status

Proposed

## Date

2026-12-14

## Context

Issues #18 and #83 need motion features and reflection measurements from the same capture. The phase correction used for filtering removes propagation information. ADR 0006 already specifies the shared output.

## Decision

We will compute mean squared motion and per-tone temporal population variance after amplitude background subtraction. For two calibrated antennas on one receiving NIC we will fit one moving component to the raw complex history and derive both path length and bearing from it. We will use a short complex difference fit with a longer shared Doppler fit when needed. See [assumptions and evidence](../dsp/DSP_ASSUMPTIONS.md).

## Consequences

The session retains its existing bounded histories. The caller supplies antenna spacing, orientation, distance bounds and a known half-plane. Single-chain sources still produce motion features. No shared type changes are required.

## Alternatives considered

Using detrended phase loses delay. Picking independent peaks can mix reflectors. Iterative multi-path estimation would require additional validation beyond the initial single-reflector fixture.
