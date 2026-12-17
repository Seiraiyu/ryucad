# Checking an assembly

```sh run=empty
ryucad init --unit mm
ryucad part create a
ryucad feature add a box --id b --param x=10 --param y=10 --param z=10
ryucad part create --assembly two
ryucad feature add two instance --id one --of a --fixed
ryucad feature add two instance --id other --of a --origin 5,0,0
ryucad interference two
```

- `interference` answers `interferences` (pairs sharing volume, with its
  estimate), `touching` and `clear`. Here the two boxes overlap by half.
- `assembly sweep` steps a motion and reports where it collides.
- `check --interference` runs it with the rest of `check`.
