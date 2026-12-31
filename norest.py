import sys
p='crates/ryueda-app/tests/library.rs'; s=open(p).read()
rest='''    // At rest: the previews move the page's rows as they come.
    frames_to(&mut h, "the page at rest", |a| {
        a.opened().is_some_and(|w| w.idle())
    });
    h.step();
    h.get_by_label("Show R1").click();
'''
assert s.count(rest)==1, s.count(rest)
open(p,'w').write(s.replace(rest,'    h.get_by_label("Show R1").click();\n'))
print("the wait at rest is out")
