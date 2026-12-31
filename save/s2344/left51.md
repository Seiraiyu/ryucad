graze73 (metres): cone r 0.1 h 0.10977480512172583; block 0.0004758266009796421 x 0.0033862880364794873 x 4.8603061667487945e-5 at (0.055724757048219276, -0.0033862880364794873, 0.04860296166748794): corner 67 nm inside the cone; intersect empty, subtract whole cone, unite refused NonManifold
graze3065: cone r 0.01 h 0.0019621410079622833; block 2.7895524077249696e-5 x 5.434764058949936e-5 x 1.0142786444475286e-6 at (0.004802860062133784, 0, 0.001013264265803081): corner 59 nm outside; intersect whole block, unite bare cone, subtract refused NonManifold
c57 is #2416, not a lost corner.
PR must say: NonManifold->Uncertain for some; cost; bars+1000-hole race from scratch commit vs main; leftovers also on #2351.
