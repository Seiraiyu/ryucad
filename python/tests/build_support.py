"""What the layer's unit tests share: a session that records what it is
sent and answers from a script of answers."""

import shutil
import tempfile
import weakref

import ryucad


class Recorder:
    """Stands for a ryucad session: ``batch`` and ``call`` are recorded in
    ``sent`` and answered by ``answers``, a list of results or exceptions
    taken in order (an empty batch answer when none is left). ``folder`` is
    the project it stands for: a new temporary folder unless given, so no
    test writes a record into the source tree."""

    def __init__(self, *answers, folder=None):
        self.answers = list(answers)
        self.sent = []
        if folder is None:
            folder = tempfile.mkdtemp(prefix="ryucad-build-test-")
            weakref.finalize(self, shutil.rmtree, folder, True)
        self.folder = folder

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
