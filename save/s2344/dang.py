p='crates/ryukei/src/boolean/divide.rs'; s=open(p).read()
s=s.replace("fn dangling(","pub(super) fn dangling(",1); open(p,'w').write(s)
p='crates/ryukei/src/boolean/mod.rs'; s=open(p).read()
s=s.replace("    let (kept, built) = if sheet {","    if std::env::var(\"TR3\").is_ok() { if let Some(f) = divide::dangling(&table, &pieces) { println!(\"DANGLE {f:?}\"); } }\n    let (kept, built) = if sheet {",1); open(p,'w').write(s)
