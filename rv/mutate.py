import sys
M={"held":("        if held(s, &t.net, pd, end) {\n            return Walked::Ended;\n        }\n        seen.push(u.id.as_str());\n        let path = super","        seen.push(u.id.as_str());\n        let path = super"),
"arc":("(None, Walked::Arc) => last?,","(None, Walked::Arc) => return None,"),
"once":("            Some(x) => x.at(s, end).filter(goes_on).collect(),","            Some(x) => x.at(s, end).filter(goes_on).take(1).collect(),"),
"bendheld":("    if held(s, &t.net, pd, at) {\n        return None;\n    }\n    Some(finding","    Some(finding")}
a,b=M[sys.argv[1]]; f="crates/ryueda/src/board/smd.rs"; t=open(f).read(); assert t.count(a)==1,(sys.argv[1],t.count(a)); open(f,"w").write(t.replace(a,b))
