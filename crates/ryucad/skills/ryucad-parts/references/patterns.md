# Patterns

A pattern copies holes, cuts and joins (its `--seed`).

## A bolt circle

Four counterbored holes round the z axis. The seed is the hole at (30, 30):

```sh run=empty
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id flange --param x=80 --param y=80 --param z=10 --origin=-40,-40,0
ryucad feature add housing sketch --id bolt-sketch --face housing/flange/3c6abb8b056a30e104ca301d87dab6ce --face-origin ""
ryucad sketch edit housing bolt-sketch '[{"op": "add", "type": "point", "id": "p1", "at": ["30 mm", "30 mm"]}]'
ryucad feature add housing hole --id bolt --sketch bolt-sketch --diameter 6.6 --depth through_all
ryucad feature add housing pattern --id bolts --seed bolt --form circular --axis z --count 4 --angle 360
ryucad rebuild housing
ryucad render housing --no-sketches --view top --out bolts.png
```

`--angle 360` spaces `--count` evenly round a whole turn; less spans the first
copy to the last. The axis may also be a circular edge or a cylindrical face,
so a pattern can go round a boss that isn't on z.

## A grid

```sh run=empty
ryucad feature add housing pattern --id grid --seed bolt --form linear --direction x --reverse --spacing 20 --count 2 --direction2 y --reverse2 --spacing2 20 --count2 2
ryucad rebuild housing
```

`--skip` leaves copies out by index. `--reverse` turns a direction round.
