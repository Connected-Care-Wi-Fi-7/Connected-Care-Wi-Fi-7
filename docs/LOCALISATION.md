
# Overview

This document compares 4 methods of localisation. Each method of localisation is explained for a 2D estimate of position. 

From my research, it seems much more complicated to calculate 3D estimates of position than 2D, and the estimate will have an extra dimension of error. Furthermore, the research papers cited all calculate 2D estimates of position, and that seems to be the standard.

I propose that we estimate 2D floor position, then present a view in 3D by moving humanoid models around the visualisation's floor. I don't think we strictly need an estimate of height; what matters is detecting location and falls.

# 1. Ellipse and Ray

Each transmitted wave travels along a different path. These paths travel different distances to the receiver, arriving at different times (ns apart), and different bearings. 

You can use the arrival delay to calculate the total distance the wave travelled, giving you an equation for an ellipse the reflector must be located. 

You can use two antennas on an NIC to calculate the angle of arrival, giving you the direction in which the reflector must be located.

Intersecting the ellipse and ray gives you the estimated position.

this method can estimate a position with a single sender-receiver link, however accuracy increases the more links you add, as you can calculate a mean position estimate, and therefore reduce expected error.

![[Pasted image 20261129155202.png|700]]

# 2.  Link Weighting

Start with the assumption that each sender-receiver link is affected only if movement happens in a strip around the line between them. 

RSSI / CSI-ratio / Motion Energy are scores which give you an estimate of how much motion is occuring in a link's strip.

Whenever a strip has motion, assign all voxels it covers the motion score. Different strips assign different scores to different voxels, some of which overlap.

The highest scoring voxel is where the links agree motion occured.

If you don't have every voxel covered by a strip, you won't detect motion there; this method requires lots of hardware to cover the whole space.

![[Pasted image 20261129155230.png|700]]

# 3. Fresnel Zones

The same idea with the same assumption as link weighting, however instead of rectangular strips, we use mathematically defined elliptic zones. Same point about having all voxels covered applies here.

![[Pasted image 20261129155251.png|700]]

# 4. Simple Tomography

The idea here is to solve simultaneous equations for the activity level in each voxel. Once again, you assume that each link is only affected by a rectangular strip (a row of voxels).

Each link is an equation. The LHS is the sum of voxel scores, the RHS is the link's motion score (again, RSSI/CSI-ratio/Motion Energy).

Solve the simultaneous equations to find the motion score for each voxel. The highest score is the one where motion occured.

Same point about having all voxels covered applies here.

![[Pasted image 20261129155315.png|700]]

# Hardware Requirements Comparison

A single BE200 has 2 TX antennas, 2 RX antennas, meaning it can be both sender and receiver. The table below is for 2D estimates. The 3D estimate would require more hardware in the height dimension.

| Method            | Minimum Hardware and Other Requirements                                                                                                                                                                                |
| ----------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Ellipse and ray   | **2+ NIC:** Two phase-coherent RX antennas are required for a bearing, one for an ellipse.                                                                                                                             |
| Link weighting    | **3+ NIC:** 1 TX antenna to 1 RX antenna for RSSI and Motion Energy, 2 RX antenna for CSI-ratio.                                                                                                                       |
| Fresnel zones     | **3+ NIC:** 1 TX to 1 RX antenna is needed to construct a single Fresnel zone. At 5GHz a 6m link's first Fresnel zone extends to ~30cm either side of the midpoint. The zones are thin, so lots of hardware is needed. |
| Simple tomography | **3+ NIC:** 1 TX to 1 RX per link, with enough hardware to cover the room. Ideally each voxel has the same coverage. <br><br>                                                                                          |

# Localisation Error Comparison

The values come from cited research papers. The cited research papers may not directly correlate with the corresponding method, as they may have done additional optimisations. Essentially, the values provided are loose estimates of error.

| Method            | Reported Localisation Error | Hardware Setup                           | Citation |
| ----------------- | --------------------------- | ---------------------------------------- | -------- |
| Ellipse and ray   | 0.75m                       | 2 ThinkPad laptops with Intel 5300 NICs. | 2        |
| Link weighting    | 0.99m                       | 16 MICA2 nodes in 4x4m grid, 2m spacing  | 3        |
| Fresnel zones     | 0.231m                      | 20 MICAz nodes in a 4x4m square          | 4        |
| Simple tomography | 1.03m                       | 34 Nodes with through-wall tracking      | 5        |

# AI Acknowledgement

The visuals were generated by ChatGPT [1]. The research papers, along with localisation error and hardware setups, were found by ChatGPT [1] and reviewed by me.

# Citations

1. OpenAI, _ChatGPT (Codex)_. Accessed: Nov. 29, 2026. [Online]. Available: [https://chatgpt.com/](https://chatgpt.com/)
2. K. Qian, C. Wu, Y. Zhang, G. Zhang, Z. Yang, and Y. Liu, “Widar2.0: Passive human tracking with a single Wi-Fi link,” in _Proc. 16th Annu. Int. Conf. Mobile Syst., Appl., Serv. (MobiSys)_, Munich, Germany, 2018, pp. 350–361, doi: [10.1145/3210240.3210314](https://doi.org/10.1145/3210240.3210314?utm_source=chatgpt.com)
3. D. Zhang, J. Ma, Q. Chen, and L. M. Ni, “An RF-based system for tracking transceiver-free objects,” [Online, Accessed 29 Nov 2026] https://www.scribd.com/document/306936882/04144758?utm_source=chatgpt.com 
4. J. Tan, X. Guo, X. Zhao, and G. Wang, “Efficient recognition of informative measurement in the RF-based device-free localization,” _Sensors_, vol. 19, no. 5, Art. no. 1219, Mar. 2019, doi: [10.3390/s19051219](https://doi.org/10.3390/s19051219)
5. J. Wilson and N. Patwari, “Through-wall motion tracking using variance-based radio tomography networks,” arXiv:0909.5417v2, Oct. 2009. [Online]. Available: [arXiv PDF](https://arxiv.org/pdf/0909.5417v2)



