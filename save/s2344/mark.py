# Scratch only: notes in the file $LOOSE_LOG each boolean where the lost-cut rule refused a look.
import sys
r=sys.argv[1]+'/crates/ryukei/src/boolean/'
def sub(f,a,b):
    s=open(r+f).read(); assert s.count(a)==1,(f,a,s.count(a)); open(r+f,'w').write(s.replace(a,b))
sub('classify.rs','''    if let Some(f) = beside_loose_ends(ops, table, pieces, classes, keeps, m) {
        return Some(f);''','''    if let Some(f) = beside_loose_ends(ops, table, pieces, classes, keeps, m) {
        LOOSE.with(|c| c.set(true));
        return Some(f);''')
sub('classify.rs','fn beside_loose_ends(','''fn beside_loose_ends(''')
s=open(r+'classify.rs').read(); s+='\nthread_local! { pub(super) static LOOSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }\n'; open(r+'classify.rs','w').write(s)
sub('mod.rs','    let (first, more) = m.noting(look);\n','''    let was = |b| classify::LOOSE.with(|c| c.replace(b));
    was(false);
    let (first, more) = m.noting(look);
    let one = was(false);
    let note = |second: &str, two: bool| {
        if one || two {
            if let Ok(p) = std::env::var("LOOSE_LOG") {
                use std::io::Write;
                let l = format!("LOOSE {op:?} tools {} first {} more {more} second {second} loose {two} at {:?}\\n", tools.len(), if one { "loose" } else { "other" }, tools.first().and_then(|t| t.body.vertices().next().map(|v| t.body.vertices[v].point)));
                let _ = std::fs::OpenOptions::new().append(true).create(true).open(p).and_then(|mut f| f.write_all(l.as_bytes()));
            }
        }
    };
''')
sub('mod.rs','m.in_first_build() || m.poll().is_err() {\n        return first;','m.in_first_build() || m.poll().is_err() {\n        note("none", false);\n        return first;')
sub('mod.rs','''        Ok((body, journal)) if usable(&body, m) => Ok((body, journal)),
        _ => first,
    }
}''','''        Ok((body, journal)) if usable(&body, m) => {
            note("built", was(false));
            Ok((body, journal))
        }
        Ok(_) => {
            note("unusable", was(false));
            first
        }
        Err(_) => {
            note("refused", was(false));
            first
        }
    }
}''')
