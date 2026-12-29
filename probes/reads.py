"""usage: reads.py <transcript.jsonl> <session folder>: every tool call naming a path outside the folder."""
import json, re, sys, collections
t, home = sys.argv[1:3]; tools = collections.Counter(); models = set()
for l in open(t):
    try: e = json.loads(l)
    except ValueError: continue
    m = e.get("message") or {}
    if isinstance(m, dict) and m.get("model"): models.add(m["model"])
    c = m.get("content") if isinstance(m, dict) else None
    for b in c if isinstance(c, list) else []:
        if b.get("type") != "tool_use": continue
        tools[b["name"]] += 1; s = json.dumps(b["input"])
        out = [p for p in re.findall(r"(?<![\w.}$*)])~?/(?:home|tmp|etc|usr|opt|var|root|proc|mnt)[^\s\"'\\;|&)]*", s) if not p.startswith(home)]
        odd = re.findall(r"\.\./|\bgit (?:log|show|grep|ls-files)\b|\$HOME|~/|\bfind /|\bcox\b|\bcurl\b|\bgh\b", s)
        if out or odd or b["name"] not in ("Bash", "Read", "Write", "Edit"): print(b["name"], sorted(set(out))[:6], sorted(set(odd)), "::", s[:260])
print(dict(tools), models)
