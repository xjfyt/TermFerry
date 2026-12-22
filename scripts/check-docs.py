"""Check the Markdown index, relative references and format. No extra dependencies."""
from pathlib import Path
import re
import sys
from urllib.parse import unquote

root = Path(__file__).resolve().parents[1]
docs = root / "docs"
pages = {root / "README.md", root / "AGENTS.md", *docs.rglob("*.md")}
errors = []
links = {}
for i, folder in enumerate(sorted(p for p in docs.iterdir() if p.is_dir() and re.match(r"^\d\d-", p.name)), 1):
    if not folder.name.startswith(f"{i:02}-"):
        errors.append(f"{folder}: non-contiguous section")
for page in sorted(pages):
    name = page.relative_to(root).as_posix()
    if page.parent != root and page.parent != docs and not name.startswith(("docs/07-", "docs/09-")):
        if not re.fullmatch(r"\d{2}-[a-z0-9]+(?:-[a-z0-9]+)*\.md",page.name):
            errors.append(f"{name}: invalid document name")
    body = re.sub(r"(?ms)^\x60{3}.*?^\x60{3}.*?$", "", page.read_text(encoding="utf-8"))
    if len(re.findall(r"(?m)^# ", body)) != 1 or not all(s in body for s in ("**维护提示**","**最后验证**")):
        errors.append(f"{name}: missing title or metadata")
    sec = sub = 0
    for line in body.splitlines():
        if line.startswith("## "):
            if sec >= 10 or not line.startswith("## " + "一二三四五六七八九十"[sec] + "、"):
                errors.append(f"{name}: {line}")
            sec += 1
            sub = 0
        if line.startswith("### "):
            sub += 1
            if sec == 0 or not line.startswith(f"### {sub}、"):
                errors.append(f"{name}: {line}")
    links[page] = set()
    for url in re.findall(r"\]\(([^)]+)\)", body):
        if url.startswith(("https://", "http://", "mailto:", "#")):
            continue
        path = (page.parent / unquote(url.split("#")[0])).resolve()
        if not path.is_relative_to(root) or not path.is_file():
            errors.append(f"{name}: broken link {url}")
        elif path in pages:
            links[page].add(path)
todo = [root / "README.md",root / "AGENTS.md"]
seen = set()
while todo:
    page = todo.pop()
    if page not in seen:
        todo.extend(links[page])
        seen.add(page)
errors.extend(f"{p}: not indexed" for p in pages - seen)
print(f"{len(pages)} pages, {len(errors)} issues")
for e in errors:
    print(e, file=sys.stderr)
sys.exit(int(bool(errors)))
