"""What the layer's unit tests share: a session that records what it is
sent and answers from a script of answers."""

import ryucad


class Recorder:
    """Stands for a ryucad session: ``batch`` and ``call`` are recorded in
    ``sent`` and answered by ``answers``, a list of results or exceptions
    taken in order (an empty batch answer when none is left)."""

    def __init__(self, *answers):
        self.answers = list(answers)
        self.sent = []

    def _next(self, method, params):
        self.sent.append((method, params))
        if not self.answers:
            return ryucad.Answer({})
        a = self.answers.pop(0)
        if isinstance(a, BaseException):
            raise a
        return ryucad.Answer(a)

    def batch(self, ops, *, expect=None, dry_run=False, rebuild=None, prune=False):
        params = {"ops": [dict(o) for o in ops]}
        if dry_run:
            params["dry_run"] = True
        return self._next("batch", params)

    def call(self, method, params=None, /, **kwargs):
        return self._next(method, {**(params or {}), **kwargs})

    def methods(self):
        return [m for m, _ in self.sent]
