import sys
p='crates/ryueda-app/tests/library.rs'; s=open(p).read()
rest='''    // At rest: the previews move the page's rows as they come.
    frames_to(&mut h, "the page at rest", |a| {
        a.opened().is_some_and(|w| w.idle())
    });
    h.step();
    h.get_by_label("Show R1").click();
'''
at=s.index('fn a_search_follows_the_library_and_a_uses_show_brings_the_sheet')
end=s.index('\n}\n',at)
body=s[at:end]
assert body.count(rest)==1, body.count(rest)
open(p,'w').write(s[:at]+body.replace(rest,'    h.get_by_label("Show R1").click();\n')+s[end:])
print("the wait at rest is out")
