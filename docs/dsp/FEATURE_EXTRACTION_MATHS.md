# How DSP estimates motion and a reflected path

[Implementation](../../crates/cc-dsp/src/feature_extraction.rs) · [Assumptions and simulator results](DSP_ASSUMPTIONS.md)

## Motion from amplitude

For each available tone, subtract the previous background estimate from the
denoised amplitude. The first reading seeds the estimate and gives zero residual.
For residual $r$ and adaptation rate $a$, the background increases by $a r$.

Motion energy is the mean of $r^2$ across available positions in the current
capture. Variance is the mean of $(r-\bar r)^2$ over available captures at one
position, including the current capture. Both use squared linear amplitude units.
Energy needs one reading and variance needs two.

## Moving phase from three captures

Use raw complex CSI because subtracting the phase slope would erase the delay.
For one tone and antenna, model three samples as a fixed background $B$ and a
moving component of constant magnitude with phase step $w$.

$$
z_j = B + A e^{i(\phi+jw)}
$$

Subtract consecutive samples. The background cancels, leaving
$d_1=z_1-z_0$ and $d_2=z_2-z_1$. Their wrapped angle difference estimates $w$.
Since $d_2=A e^{i(\phi+2w)}(1-e^{-iw})$, the moving phase at the latest capture is

$$
\arg d_2 - \arg(1-e^{-iw}).
$$

The fit rejects unequal step magnitudes outside a 5% tolerance and phase steps
near zero or half a turn. It checks agreement across antennas and scales each
RX 0 phase step by centre frequency divided by tone frequency before comparing tones.

## Doppler fallback

With 17 captures, subtract each channel's complex mean. For each trial wave
$e^{-2\pi i k j/128}$, sample index $j=0$ is the newest capture. Search both
signs of $k$ from magnitude 3 through 63. Subtract the wave's mean too.

For centred samples $x$ and centred wave $u$, the projection
$P=\sum_j x_j\overline{u_j}$ gives matched energy $|P|^2 / \sum_j |u_j|^2$.
Choose one wave that maximises total matched energy. It must explain more than
50% of each channel's energy and more than 80% overall. Use each channel's
projection angle as its moving phase.

## From phase to distance and direction

Let $s$ be antenna spacing, $c$ the speed of light and $f$ the tone frequency.
For phases $a,b$ on RX 0 and RX 1, compute the wrapped difference $\delta=b-a$
modulo a full turn. Estimate the direction cosine $q_f=c\delta/(2\pi f s)$.
Unwrap the midpoint phase $a+\delta/2$ across increasing frequencies.

A path of length $L$ contributes $-2\pi f L/c$ radians. Fit a straight line
to midpoint phase against frequency. Its slope $m$ gives midpoint distance.
With $q$ the mean direction cosine, the correction to RX 0 gives

$$
L_{\mathrm{RX0}}=-\frac{mc}{2\pi}+\frac{s q}{2}.
$$

Require a distance above the direct separation and at most the configured
maximum. The fitted phase residuals and direction cosine deviations must each
stay within 0.05 for the short fit or 0.2 for Doppler. Phase errors are in
radians and direction cosines are dimensionless.

For $|q|<1$, add $\arccos(q)$ to the mounting angle for the left side or
subtract it for the right side, then wrap to $[-\pi,\pi)$. This gives a
floor-plan bearing only under the zero-elevation assumption.
