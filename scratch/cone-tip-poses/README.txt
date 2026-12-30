9,638 poses (index 0..9637) of a cone and a box, three booleans each: 830 on a grid or slim cones, the rest seeded.
zz_poses_volume.rs and zz_poses_mesh.rs are tests for crates/ryukei/tests/ (both list the same poses in the same order;
N=8000 is the full set, ONLY=<file of indices> takes some). Run in release with --nocapture:
  P <pose> <sub> <int> <uni> <hashes> | <name> ... volumes; a refusal prints its kind in place of ok<faces>
  MH/MR <pose><S|I|U>: mesh at three qualities, or refused.
results.txt, recorded on 715ec60c1 (cox/pick-0.13.6-kernel), NOT on main:
  right     volume within 10 nm over the surface of an independent reference (truth.py)
  as_v0135  built, and meshes byte for byte as v0.13.5's does; volume not checked against the reference
  unjudged  built, no verdict
