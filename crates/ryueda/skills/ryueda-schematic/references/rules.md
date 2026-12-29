# Rules: your own checks, in lint and check

A **rule** is a check you write: what it selects (`select`, the same query `ryueda select` takes) and what it requires of each subject (`require`). Rules are judged while you draw, beside the built-in lint. Their findings carry the code `user_<id>` and lower the sheet's score by their weight. `check` reports them as `lint_rule`, or as `lint_mandatory` for a rule that says it is mandatory (`"mandatory": true`): the organisation's, a library's or the project's own.

Rules come in layers, each named by a prefix of the rule's full ID:

| Layer | Full ID | Where it lives | Written with |
|---|---|---|---|
| organisation | `org:<id>` | the library project `schematic.style_from` names, `rules/` | `lint rule add --org` |
| a library | `lib/<alias>:<id>` | that library's `rules/`; it judges only the library's own parts | `lint rule add --library ALIAS` |
| the project | `project:<id>` | `rules/<id>.json` | `lint rule add` |
| you | `me:<id>` | your own preferences (`lint.rules`), on this machine only | `lint rule add --personal` |

Your own rules show in `lint`, `describe` and the window. They never fail `check`, and they never move the layout.

## A naming rule

```sh run=divider
ryueda lint rule add --id caps --what "Nets named in capitals" --select kind=net --require '{"name":"/^[A-Z0-9_]+$/"}'
ryueda lint rule list
ryueda lint rule test project:caps
ryueda lint rule edit project:caps --weight 3 --severity error
ryueda lint rule show project:caps
ryueda lint rule remove project:caps
```

`name` takes a glob (`*_N`, where `#` stands for digits) or a regex written `/…/`. `{"naming": "active_low"}` holds active-low nets to the project's standard (`~{RESET}` or `RESET_N`). `lint rule test` judges a rule over every laid-out block and saves nothing. A write's `--dry-run` gives each block's score before and after, and the findings that came and went.

## A decoupling rule that steers the layout

```json
{"kind": "ryueda.rule", "format": 1, "id": "dec_left",
 "what": "Decoupling left of its IC",
 "select": {"all": [{"kind": "component"}, {"idiom": "decoupling"}]},
 "require": {"position": {"of": {"name": "U3"}, "side": "left"}}}
```

```sh
ryueda lint rule add --json @dec_left.json
ryueda layout --relayout top
```

Placement and drawing requirements (`position`, `aligned`, `orient`, `in_region`, `on_sheet`, `drawn_as`) steer the layout as well as judge it. Each becomes an instruction the layout follows, never stored in `layout.json`. A written `place` instruction wins over a rule. Where a rule's instruction can't hold, because a written instruction says otherwise or it would break a hard rule, the layout gives way and notes `rule_overridden` with the rule and what overrode it. Electrical requirements (`part_on_net`, `value`, `pulled_to`, `connected_to`) judge the flattened netlist, once per placed occurrence:

```json
{"kind": "ryueda.rule", "format": 1, "id": "iovdd_cap",
 "what": "Each IOVDD has 100 nF to ground",
 "select": {"all": [{"kind": "pin"}, {"pin_name": "IOVDD"}]},
 "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "100nF"}}}
```

## A mandatory organisation rule

```json
{"kind": "ryueda.rule", "format": 1, "id": "active_low",
 "what": "Active-low nets in the standard's form", "severity": "error", "mandatory": true,
 "select": {"kind": "net"}, "require": {"naming": "active_low"}}
```

```sh
ryueda lint rule add --org --json @active_low.json
ryueda lint --explain org:active_low
```

A mandatory rule (or one the organisation's `style.json` locks with `lint.rules.org:<id>`) keeps the organisation's severity and weight. A project's `lint.json` setting it is refused with `style_locked`. Otherwise `lint configure --weight org:<id>=5` and `--severity` tune any rule by its full ID.

A rule whose `select` is a thing on a board (`part`, `pad`, `track`, `via`, `pour`, `net` with a board's requirement, `silk`) judges the boards instead: see the board skill's [board lint](../../ryueda-board/references/board-lint.md).

## Testing a rule

Give a rule cases: each is a project under `rules/<id>.test/<case>/` with an `expect.json` listing the findings it should give.

```json
{"findings": [{"code": "user_caps", "rule": "project:caps", "refs": ["lower_case"]}]}
```

```sh
ryueda lint test
ryueda lint test project:caps
```

A case that gives other findings fails with `check_failed`, naming the extra and missing ones.

## Errors

| Code | Meaning | Fix |
|---|---|---|
| `rule_invalid` | a rule file's field is wrong, at its JSON pointer (a requirement its kind can't take, a bad pattern) | fix the field `check` names |
| `duplicate_id` | `lint rule add` with an ID the layer already has | `lint rule edit` it, or pick another `--id` |
| `style_locked` | `lint.json` changes a rule the organisation decides | leave it; ask whoever owns the organisation's library |
| `check_failed` | `lint test`: a case gave findings its `expect.json` doesn't list | fix the rule, or the case |
