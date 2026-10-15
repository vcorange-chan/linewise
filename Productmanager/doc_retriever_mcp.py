#!/usr/bin/env python3
"""
逐句(linewise) 文档向量检索 MCP Server
使用火山方舟 doubao-embedding-vision 模型，SQLite 存向量，余弦相似度检索。

依赖: pip install mcp requests
启动: python doc_retriever_mcp.py
  环境变量:
    ARK_API_KEY=火山方舟密钥
    DOC_RETRIEVER_DB=doc_vectors.db
    DOC_INDEX_DIR=./docs
"""

import hashlib
import json
import os
import sqlite3
import struct
from pathlib import Path

import requests
from mcp.server.mcpserver import MCPServer

# ──────────────── 配置 ────────────────

ARK_BASE_URL = "https://ark.cn-beijing.volces.com/api/coding/v3"
ARK_EMBED_URL = f"{ARK_BASE_URL}/embeddings/multimodal"
ARK_API_KEY = os.environ.get("ARK_API_KEY", "")
EMBED_DIM = 1024
MODEL_NAME = "doubao-embedding-vision-251215"
DB_PATH = os.environ.get("DOC_RETRIEVER_DB", "doc_vectors.db")
DEFAULT_INDEX_DIR = os.environ.get("DOC_INDEX_DIR", "./docs")
MAX_CHUNK_CHARS = 800
MIN_CHUNK_CHARS = 20


# ──────────────── 向量序列化 ────────────────

def vec_to_blob(vec):
    return struct.pack(f"{len(vec)}f", *vec)

def blob_to_vec(blob):
    n = len(blob) // 4
    return list(struct.unpack(f"{n}f", blob))


# ──────────────── Embedding API ────────────────

def embed_text(text):
    if not ARK_API_KEY:
        raise ValueError("未设置 ARK_API_KEY 环境变量")
    resp = requests.post(
        ARK_EMBED_URL,
        headers={"Content-Type": "application/json", "Authorization": f"Bearer {ARK_API_KEY}"},
        json={
            "model": MODEL_NAME,
            "input": [{"type": "text", "text": text}],
            "dimensions": EMBED_DIM,
            "encoding_format": "float",
        },
        timeout=30,
    )
    resp.raise_for_status()
    data = resp.json()["data"]
    # API返回 data.embedding (对象) 或 data[0].embedding (数组)，兼容两种
    if isinstance(data, list):
        return data[0]["embedding"]
    return data["embedding"]


def cosine_similarity(a, b):
    return sum(x * y for x, y in zip(a, b))


# ──────────────── 文档分块 ────────────────

def chunk_markdown(content, source_file):
    chunks = []
    for para in content.split("\n\n"):
        para = para.strip()
        if len(para) < MIN_CHUNK_CHARS:
            continue
        heading = ""
        for line in para.split("\n"):
            if line.startswith("#"):
                heading = line.strip("# ").strip()
                break
        if len(para) > MAX_CHUNK_CHARS:
            sub_parts, current = [], ""
            for line in para.split("\n"):
                if len(current) + len(line) > MAX_CHUNK_CHARS and current:
                    sub_parts.append(current.strip())
                    current = line
                else:
                    current = current + "\n" + line if current else line
            if current.strip():
                sub_parts.append(current.strip())
            for sp in sub_parts:
                if len(sp) >= MIN_CHUNK_CHARS:
                    chunks.append({"source": source_file, "heading": heading, "text": sp})
        else:
            chunks.append({"source": source_file, "heading": heading, "text": para})
    return chunks


# ──────────────── SQLite ────────────────

def get_db():
    conn = sqlite3.connect(DB_PATH)
    conn.execute("""
        CREATE TABLE IF NOT EXISTS doc_chunks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source TEXT NOT NULL, heading TEXT, chunk_index INTEGER,
            text TEXT NOT NULL, embedding BLOB,
            created_at TEXT DEFAULT (datetime('now'))
        )
    """)
    conn.execute("CREATE INDEX IF NOT EXISTS idx_source ON doc_chunks(source)")
    conn.execute("""
        CREATE TABLE IF NOT EXISTS doc_files (
            source TEXT PRIMARY KEY, content_hash TEXT NOT NULL,
            chunks INTEGER, indexed_at TEXT DEFAULT (datetime('now'))
        )
    """)
    conn.commit()
    return conn


# ──────────────── MCP Server ────────────────

mcp = MCPServer("doc-retriever")


@mcp.tool()
def search(query: str, top_k: int = 5) -> str:
    """语义检索项目文档。输入自然语言问题，返回最相关的文档段落。
    比读整个文件省 80%+ token。优先使用此工具查找文档信息。"""
    conn = get_db()
    count = conn.execute("SELECT COUNT(*) FROM doc_chunks WHERE embedding IS NOT NULL").fetchone()[0]
    if count == 0:
        return f"索引为空。请先调用 index 工具索引文档目录。默认目录: {DEFAULT_INDEX_DIR}"

    query_vec = embed_text(query)
    rows = conn.execute(
        "SELECT id, source, heading, text, embedding FROM doc_chunks WHERE embedding IS NOT NULL"
    ).fetchall()

    scored = []
    for row in rows:
        _, source, heading, text, emb_blob = row
        doc_vec = blob_to_vec(emb_blob)
        score = cosine_similarity(query_vec, doc_vec)
        scored.append({"source": source, "heading": heading or "(无标题)", "text": text, "score": round(score, 4)})

    scored.sort(key=lambda x: x["score"], reverse=True)
    results = scored[:top_k]

    lines = [f"检索: {query}", f"找到 {len(results)} 条结果:", ""]
    for i, r in enumerate(results, 1):
        lines.append(f"--- 结果 {i} (相似度: {r['score']}) ---")
        lines.append(f"来源: {r['source']} | 标题: {r['heading']}")
        lines.append(r["text"])
        lines.append("")
    conn.close()
    return "\n".join(lines)


@mcp.tool()
def index(dir_path: str = "", rebuild: bool = False) -> str:
    """索引指定目录下的 .md 文件，生成向量存入 SQLite。首次使用前必须运行一次。"""
    dir_path = dir_path or DEFAULT_INDEX_DIR
    dir_path = Path(dir_path)
    if not dir_path.exists():
        return f"错误：目录不存在: {dir_path}"

    conn = get_db()
    if rebuild:
        conn.execute("DELETE FROM doc_chunks")
        conn.execute("DELETE FROM doc_files")
        conn.commit()

    md_files = sorted(dir_path.glob("**/*.md"))
    if not md_files:
        return f"未找到 .md 文件: {dir_path}"

    total_chunks, errors = 0, 0
    progress = []
    for md_file in md_files:
        source_name = md_file.name
        content = md_file.read_text(encoding="utf-8")
        content_hash = hashlib.md5(content.encode("utf-8")).hexdigest()

        # 内容哈希增量：未变更跳过
        if not rebuild:
            row = conn.execute("SELECT content_hash FROM doc_files WHERE source = ?", (source_name,)).fetchone()
            if row is not None and row[0] == content_hash:
                progress.append(f"  跳过（内容未变更）: {source_name}")
                continue

        # 任何非跳过路径：INSERT 前先清除该文件旧块
        # （覆盖：内容已变更、上次 partial 失败的残留块、真实新文件）
        deleted = conn.execute("DELETE FROM doc_chunks WHERE source = ?", (source_name,)).rowcount
        conn.execute("DELETE FROM doc_files WHERE source = ?", (source_name,))
        if rebuild:
            progress.append(f"  处理: {source_name}")
        elif deleted > 0:
            progress.append(f"  更新（清除 {deleted} 个旧块）: {source_name}")
        else:
            progress.append(f"  处理（新文件）: {source_name}")

        chunks = chunk_markdown(content, source_name)
        if not chunks:
            continue
        file_errors = 0
        for i, chunk in enumerate(chunks):
            try:
                vec = embed_text(chunk["text"])
                conn.execute(
                    "INSERT INTO doc_chunks (source, heading, chunk_index, text, embedding) VALUES (?, ?, ?, ?, ?)",
                    (chunk["source"], chunk["heading"], i, chunk["text"], vec_to_blob(vec))
                )
                total_chunks += 1
            except Exception as e:
                errors += 1
                file_errors += 1
                progress.append(f"  ✗ {source_name} 块{i}: {e}")
        # 全部块嵌入成功才登记文件哈希（部分失败则下次运行重试该文件）
        if file_errors == 0:
            conn.execute(
                "INSERT OR REPLACE INTO doc_files (source, content_hash, chunks) VALUES (?, ?, ?)",
                (source_name, content_hash, len(chunks))
            )
        else:
            progress.append(f"  ⚠ {source_name} 有 {file_errors} 个块失败，未登记哈希（下次运行将重试）")
        conn.commit()
        progress.append(f"  ✓ {source_name}: {len(chunks)} 块")

    conn.close()
    return f"索引完成: {total_chunks} 个文本块, {errors} 个错误\n" + "\n".join(progress)


@mcp.tool()
def stats() -> str:
    """查看当前文档索引的统计信息（已索引文件数、文本块数等）"""
    conn = get_db()
    total = conn.execute("SELECT COUNT(*) FROM doc_chunks").fetchone()[0]
    with_emb = conn.execute("SELECT COUNT(*) FROM doc_chunks WHERE embedding IS NOT NULL").fetchone()[0]
    sources = conn.execute("SELECT source, COUNT(*) FROM doc_chunks GROUP BY source ORDER BY source").fetchall()
    conn.close()
    lines = [f"总文本块数: {total}", f"已向量化: {with_emb}", f"文件数: {len(sources)}", "", "各文件:"]
    for s, c in sources:
        lines.append(f"  {s}: {c} 块")
    return "\n".join(lines)


if __name__ == "__main__":
    mcp.run()
