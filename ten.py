import re
p='crates/ryueda-app/tests/frames.rs'; s=open(p).read()
i=s.index("#[test]",s.rindex("}\n",0,s.index("fn an_agents_board_track_write_is_drawn_within_300ms")))
j=s.index("\n}\n",s.index("fn an_agents_board_track_write_is_drawn_within_300ms"))+3
b=s[i:j].replace("an_agents_board_track_write_is_drawn_within_300ms","ten_agents_writes_drawn").replace('"scale-board-write"','"scale-board-ten"')
b=re.sub(r"#\[test\]\n(?:#\[[^\n]*\n)*(?:#\[cfg_attr\([^]]*\]\n)?",'#[test]\n#[ignore = "scratch"]\n',b)
k=b.index("    let start = Instant::now();\n    while !(h.state()")
head,loop=b[:k],b[k:]
loop=loop.replace("spec.occurrence(1)","spec.occurrence(1 + k * 37)")
loop=loop[:loop.rindex("    assert!(drawn <= bar")]
loop=re.sub(r'    println!\(\n.*?\n    \);\n','    println!("TEN {k} {:.1} ms, {frames} frames, since {}", drawn.as_secs_f64() * 1e3, asked["since"].is_string());\n',loop,flags=re.S)
b=head+"    for k in 0..10 {\n"+loop+"    }\n    let _ = info;\n}\n"
open(p,'w').write(s+"\n"+b)
