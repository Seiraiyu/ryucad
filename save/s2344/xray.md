`in_x_ray_a_row_chosen_in_the_tree_is_solid` (added by #2525) failed once in CI's "ubuntu-latest (window tests)" job, on a pull request that only changes ryukei's booleans (#2523 at c1364bc3b): [the job](https://github.com/Seiraiyu/ryucad/actions/runs/52856156599/job/163643870723).

```
panicked at crates/ryucad-app/tests/window.rs:10902:5:
assertion failed: std::sync::Arc::ptr_eq(&was, &kept(&mut h))
```

The assertion takes the view's list of glass parts, steps five frames, and expects the same `Arc` back. Just before it, the test waits only until `ws.idle()`. I haven't reproduced it or found the cause. My guess is that something still arrives in those five frames and the list is rightly worked out again.

Wanted: the test waits for whatever that is, or, if nothing should arrive, the list is kept.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
