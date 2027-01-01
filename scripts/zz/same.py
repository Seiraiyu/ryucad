"""Scratch (#2612): main's appearance.rs beside the new one, as old_appearance."""
import subprocess, sys
s = subprocess.check_output(["git", "show", sys.argv[1] + ":crates/ryucad/src/appearance.rs"], text=True)
i = s.index("#[cfg(test)]\npub(crate) mod tests")
open("crates/ryucad/src/old_appearance.rs", "w").write(s[:i])
p = "crates/ryucad/src/lib.rs"; t = open(p).read()
assert t.count("pub mod appearance;") == 1
open(p, "w").write(t.replace("pub mod appearance;", "pub mod appearance;\n#[allow(warnings)]\npub mod old_appearance;"))
