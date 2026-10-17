#!/usr/bin/env python3
"""check-drift: md↔html 漂移检测（md 为唯一源）

规则：
  1. md 标题与 ADR-U0-xx / ADR-CODEX-xx 标记，归一化后必须出现在 html 文本中
     （标题匹配取主词前 10 字符子串——html title 常省略括号后缀）
  2. md 与 html 均不得残留作废表述（删段公式/逐帧等长/×2 封顶 15d 等）
  3. 孤儿 html（无对应 md）视为单源破坏

退出码：0=无漂移；1=发现漂移（CI 用）
用法：python check-drift.py [root]
"""
import re
import sys
from pathlib import Path

STALE_PATTERNS = [
    "输出时长=输入时长−Σ有效静音区间",
    "输出时长=输入−Σ",
    "逐帧等长",
    "×2封顶15d",
    "×2、封顶15d",
    "播放高亮唯一来源",
]
ADR_MARKER = re.compile(r"ADR-(?:U0|CODEX)-\d+")

def norm(s: str) -> str:
    s = s.replace("（", "(").replace("）", ")").replace("：", ":")
    return re.sub(r"\s+", "", s)

def md_key_lines(md: str) -> list[str]:
    keys = []
    for line in md.splitlines():
        s = line.strip()
        if s.startswith("#"):
            t = s.lstrip("#").strip()
            if t:
                keys.append(t.split("：")[0].split(":")[0][:30])
        keys.extend(ADR_MARKER.findall(s))
    return [k for k in keys if k]

def strip_tags(html: str) -> str:
    return re.sub(r"<[^>]+>", " ", html)

def check_pair(md: Path, html: Path, drifts: list[str]) -> None:
    m = md.read_text(encoding="utf-8")
    h = html.read_text(encoding="utf-8")
    htext = norm(strip_tags(h))
    html_markers = set(ADR_MARKER.findall(htext))
    for k in md_key_lines(m):
        if ADR_MARKER.fullmatch(k):
            hit = k in html_markers
        else:
            nk = norm(k)
            hit = nk[:10] in htext or nk in htext
        if not hit:
            kind = "裁定缺失" if ADR_MARKER.fullmatch(k) else "标题缺失"
            drifts.append(f"[{kind}] {html.name}: md『{k}』")
    for pat in STALE_PATTERNS:
        np = norm(pat)
        if np in norm(m) or np in htext:
            drifts.append(f"[作废残留] {html.name}: 『{pat}』")

def main(root: Path) -> int:
    drifts, pairs = [], []
    for sub in ["Productmanager/docs", "Productmanager/docs/diagrams"]:
        d = root / sub
        if not d.is_dir():
            drifts.append(f"[缺目录] {sub}")
            continue
        before = len(pairs)
        for md in sorted(d.glob("*.md")):
            html = md.with_suffix(".html")
            if html.exists():
                pairs.append((md, html))
        for html in sorted(d.glob("*.html")):
            if not html.with_suffix(".md").exists():
                drifts.append(f"[孤儿html] {html.name} 无对应 md")
        if len(pairs) == before:
            drifts.append(f"[零检查] {sub} 无 md/html 配对")
    for md, html in pairs:
        check_pair(md, html, drifts)
    if drifts:
        print(f"漂移 {len(drifts)} 处：")
        print("\n".join(drifts))
        return 1
    print(f"OK: 检查 {len(pairs)} 对 md/html 的标题及 ADR 标记，无指定作废表述，无孤儿；未检查全文一致性")
    return 0

if __name__ == "__main__":
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]
    sys.exit(main(root))
