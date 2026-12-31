DRAFT for #2544's text and note. Lines marked (PENDING) wait for a result.

For the PR:
- These cuts are refused in 0.13, not built. Of 45,000 results over 15,000 layouts, 308 went from built to refused; nothing else changed, and none went from refused to built. 306 of the 308 were wrong bodies. The other 2 are one layout, a cut and an intersect, 16.7 nm from touching a cylinder; main refuses them as well.
- Caveat: the layouts are built with an edge 2 to 120 nm from touching, so an exception for shapes within about 0.1 um of touching covers nearly all of them. The evidence is that 306 of the 308 were wrong, not that they were close.
- Control: of 100 random results that both kernels build alike, the same two checks called 99 right and none wrong; one was undecided, at a point 44 nm from a surface (#2416).
- 119 of the 308 have a cone or frustum as target; main refuses all of them. 189 have a sphere, cylinder or torus; main refuses 111 and builds 78 right, through #2523's second look. Those 78 will build in v0.14.
- (PENDING: the 242 rerun) Each layout was compared on one machine, both kernels on the same inputs. The layouts were split over two machines.
- The same layout number can give different bytes on two machines, because the generator used the system's maths and could draw a dimension a last bit apart. That is expected: different inputs give different bytes. The rule is that the same input bits give the same bytes on every machine, and it was checked: 300 results from one set of input bits are the same on a Xeon E5-2650 and an AMD EPYC 7763. The generator now uses ryu_math.

Note for release-13p7 (NEXT patch, not v0.13.7): the agreed note, plus "Some of these cuts will build in v0.14."
