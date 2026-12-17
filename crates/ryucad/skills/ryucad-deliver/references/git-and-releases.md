# Git and releases

A project is plain files in Git. Run `ryucad git install` once per clone (the
installers register it globally), and `git diff` and `git merge` understand
features.

```sh
ryucad diff --model
ryucad merge status
ryucad release propose plate
ryucad release list
ryucad release check
```

- `diff` says what changed (features, parameters, sketch entities), and with
  `--model` what that did to the bodies.
- A release records a part's revision with its content hash.
  `release package` builds the deliverable zip.
- Commit the feature files. Never commit renders or exports: they are
  derived.
