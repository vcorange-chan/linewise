#!/usr/bin/env python3
"""
逐句(linewise) 项目文档向量检索工具
使用火山方舟 doubao-embedding-vision 模型，SQLite 存向量，余弦相似度检索。

用法:
  # 首次索引 docs 目录下所有 .md 文件
  python doc_retriever.py index ./docs

  # 重新索引（清空旧数据）
  python doc_retriever.py index ./docs --rebuild

  # 检索
  python doc_retriever.py search "静音预处理怎么实现"

  # 检索，返回更多结果
  python doc_retriever.py search "技术架构分层" --top 10

  # 以 JSON 格式输出（方便其他程序/大模型调用）
  python doc_retriever.py search "听写判分规则" --json

  # 作为模块导入（在其他Python脚本/API服务中使用）
  from doc_retriever import DocRetriever
  retriever = DocRetriever()
  results = retriever.search("静音预处理怎么实现", top_k=5)

其他大模型如何调用:
  方法1（命令行）: 在prompt中告诉AI运行
    python doc_retriever.py search "你的问题" --json
    AI拿到JSON结果后直接使用，不需要读全文

  方法2（HTTP服务模式）: 启动服务后，AI通过HTTP调用
    python doc_retriever.py serve --port 8765
    然后AI调用: curl "http://localhost:8765/search?q=静音预处理"
"""

import argparse
import hashlib
import json
import os
import sqlite3
import struct
import sys
from pathlib import Path

import requests

# ──────────────── 配置 ────────────────

# 火山方舟 API（用户提供的 Coding Plan 端点）
ARK_BASE_URL = "https://ark.cn-beijing.volces.com/api/coding/v3"
ARK_EMBED_URL = f"{ARK_BASE_URL}/embeddings/multimodal"
ARK_API_KEY = os.environ.get("ARK_API_KEY", "")

# 向量维度（1024 省空间，精度足够文档检索）
EMBED_DIM = 1024
MODEL_NAME = "doubao-embedding-vision-251215"

# SQLite 数据库路径（默认放在脚本同目录）
DB_PATH = os.environ.get("DOC_RETRIEVER_DB", "doc_vectors.db")

# 文档分块策略
CHUNK_BY = "paragraph"  # paragraph | heading
MAX_CHUNK_CHARS = 800   # 超过此长度的段落进一步切分
MIN_CHUNK_CHARS = 20    # 太短的段落跳过


# ──────────────── 向量序列化 ────────────────

def vec_to_blob(vec: list[float]) -> bytes:
    """浮点列表 → SQLite BLOB（紧凑二进制）"""
    return struct.pack(f"{len(vec)}f", *vec)

def blob_to_vec(blob: bytes) -> list[float]:
    """SQLite BLOB → 浮点列表"""
    n = len(blob) // 4
    return list(struct.unpack(f"{n}f", blob))


# ──────────────── Embedding API 调用 ────────────────

def embed_text(text: str, api_key: str = None) -> list[float]:
    """调用火山方舟 doubao-embedding-vision 将文本转向量"""
    key = api_key or ARK_API_KEY
    if not key:
        raise ValueError(
            "未设置 ARK_API_KEY 环境变量。\n"
            "  Linux/Mac: export ARK_API_KEY='你的key'\n"
            "  Windows:   set ARK_API_KEY=你的key"
        )

    resp = requests.post(
        ARK_EMBED_URL,
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {key}",
        },
        json={
            "model": MODEL_NAME,
            "input": [{"type": "text", "text": text}],
            "dimensions": EMBED_DIM,
            "encoding_format": "float",
        },
        timeout=30,
    )
    resp.raise_for_status()
    data = resp.json()
    # API返回 data.embedding (对象) 或 data[0].embedding (数组)，兼容两种
    if isinstance(data["data"], list):
        return data["data"][0]["embedding"]
    return data["data"]["embedding"]


def embed_batch(texts: list[str], api_key: str = None) -> list[list[float]]:
    """批量转向量（逐条调用，避免API限制；可后续优化为真批量）"""
    results = []
    for i, text in enumerate(texts):
        try:
            vec = embed_text(text, api_key)
            results.append(vec)
            print(f"  [{i+1}/{len(texts)}] ✓ {text[:40]}...")
        except Exception as e:
            print(f"  [{i+1}/{len(texts)}] ✗ 失败: {e}")
            results.append(None)
    return results


# ──────────────── 余弦相似度 ────────────────

def cosine_similarity(a: list[float], b: list[float]) -> float:
    """计算两个向量的余弦相似度（向量已归一化时等价于点积）"""
    # doubao-embedding-vision 输出已归一化，直接点积
    return sum(x * y for x, y in zip(a, b))


# ──────────────── 文档分块 ────────────────

def chunk_markdown(content: str, source_file: str) -> list[dict]:
    """将 markdown 文档切成可检索的块"""
    chunks = []

    if CHUNK_BY == "heading":
        # 按 markdown 标题分块
        current_heading = ""
        current_lines = []

        for line in content.split("\n"):
            if line.startswith("#"):
                if current_lines and len("".join(current_lines).strip()) >= MIN_CHUNK_CHARS:
                    text = "\n".join(current_lines).strip()
                    chunks.append({
                        "source": source_file,
                        "heading": current_heading,
                        "text": text,
                    })
                current_heading = line.strip("# ").strip()
                current_lines = [line]
            else:
                current_lines.append(line)

        # 最后一块
        if current_lines and len("".join(current_lines).strip()) >= MIN_CHUNK_CHARS:
            text = "\n".join(current_lines).strip()
            chunks.append({
                "source": source_file,
                "heading": current_heading,
                "text": text,
            })
    else:
        # 按段落（空行分隔）分块
        paragraphs = content.split("\n\n")
        for para in paragraphs:
            para = para.strip()
            if len(para) < MIN_CHUNK_CHARS:
                continue
            # 超长段落按句号/换行进一步切
            if len(para) > MAX_CHUNK_CHARS:
                sub_parts = []
                current = ""
                for line in para.split("\n"):
                    if len(current) + len(line) > MAX_CHUNK_CHARS and current:
                        sub_parts.append(current.strip())
                        current = line
                    else:
                        current = current + "\n" + line if current else line
                if current.strip():
                    sub_parts.append(current.strip())

                # 尝试从块内提取最近的标题
                heading = _extract_heading(para)
                for sp in sub_parts:
                    if len(sp) >= MIN_CHUNK_CHARS:
                        chunks.append({
                            "source": source_file,
                            "heading": heading,
                            "text": sp,
                        })
            else:
                heading = _extract_heading(para)
                chunks.append({
                    "source": source_file,
                    "heading": heading,
                    "text": para,
                })

    return chunks


def _extract_heading(text: str) -> str:
    """从文本块中提取最近的 markdown 标题"""
    lines = text.split("\n")
    for line in lines:
        if line.startswith("#"):
            return line.strip("# ").strip()
    return ""


# ──────────────── SQLite 存储 ────────────────

def init_db(db_path: str = DB_PATH) -> sqlite3.Connection:
    """初始化 SQLite 数据库"""
    conn = sqlite3.connect(db_path)
    conn.execute("""
        CREATE TABLE IF NOT EXISTS doc_chunks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source TEXT NOT NULL,          -- 源文件名
            heading TEXT,                  -- 所属标题
            chunk_index INTEGER,           -- 文件内块序号
            text TEXT NOT NULL,            -- 块文本
            embedding BLOB,                -- 向量（二进制）
            created_at TEXT DEFAULT (datetime('now'))
        )
    """)
    conn.execute("CREATE INDEX IF NOT EXISTS idx_source ON doc_chunks(source)")
    conn.execute("""
        CREATE TABLE IF NOT EXISTS doc_files (
            source TEXT PRIMARY KEY,       -- 源文件名
            content_hash TEXT NOT NULL,    -- 文件内容 md5（增量索引依据）
            chunks INTEGER,                -- 该文件的块数
            indexed_at TEXT DEFAULT (datetime('now'))
        )
    """)
    conn.commit()
    return conn


# ──────────────── 核心类 ────────────────

class DocRetriever:
    """文档向量检索器"""

    def __init__(self, db_path: str = DB_PATH, api_key: str = None):
        self.db_path = db_path
        self.api_key = api_key or ARK_API_KEY
        self.conn = init_db(db_path)

    def index_directory(self, dir_path: str, rebuild: bool = False) -> int:
        """索引目录下所有 .md 文件，返回索引的块数"""
        dir_path = Path(dir_path)
        if not dir_path.exists():
            raise FileNotFoundError(f"目录不存在: {dir_path}")

        if rebuild:
            self.conn.execute("DELETE FROM doc_chunks")
            self.conn.execute("DELETE FROM doc_files")
            self.conn.commit()
            print("已清空旧索引")

        md_files = sorted(dir_path.glob("**/*.md"))
        if not md_files:
            print(f"未找到 .md 文件: {dir_path}")
            return 0

        total_chunks = 0
        for md_file in md_files:
            source_name = md_file.name
            content = md_file.read_text(encoding="utf-8")
            content_hash = hashlib.md5(content.encode("utf-8")).hexdigest()

            # 内容哈希增量：未变更跳过
            if not rebuild:
                row = self.conn.execute(
                    "SELECT content_hash FROM doc_files WHERE source = ?", (source_name,)
                ).fetchone()
                if row is not None and row[0] == content_hash:
                    print(f"  跳过（内容未变更）: {source_name}")
                    continue

            # 任何非跳过路径：INSERT 前先清除该文件旧块
            # （覆盖：内容已变更、上次 partial 失败的残留块、真实新文件）
            deleted = self.conn.execute(
                "DELETE FROM doc_chunks WHERE source = ?", (source_name,)
            ).rowcount
            self.conn.execute("DELETE FROM doc_files WHERE source = ?", (source_name,))
            if rebuild:
                print(f"\n处理: {source_name}")
            elif deleted > 0:
                print(f"\n更新（清除 {deleted} 个旧块）: {source_name}")
            else:
                print(f"\n处理（新文件）: {source_name}")

            chunks = chunk_markdown(content, source_name)

            if not chunks:
                continue

            # 批量转向量
            texts = [c["text"] for c in chunks]
            embeddings = embed_batch(texts, self.api_key)

            errors = sum(1 for e in embeddings if e is None)

            # 存入 SQLite
            for i, (chunk, emb) in enumerate(zip(chunks, embeddings)):
                if emb is None:
                    continue
                self.conn.execute(
                    "INSERT INTO doc_chunks (source, heading, chunk_index, text, embedding) VALUES (?, ?, ?, ?, ?)",
                    (chunk["source"], chunk["heading"], i, chunk["text"], vec_to_blob(emb))
                )
                total_chunks += 1

            # 全部块嵌入成功才登记文件哈希（部分失败则下次运行重试该文件）
            if errors == 0:
                self.conn.execute(
                    "INSERT OR REPLACE INTO doc_files (source, content_hash, chunks) VALUES (?, ?, ?)",
                    (source_name, content_hash, len(chunks))
                )
            else:
                print(f"  ⚠ {source_name} 有 {errors} 个块嵌入失败，未登记哈希（下次运行将重试）")

            self.conn.commit()

        print(f"\n索引完成: 新增/更新 {total_chunks} 个文本块")
        return total_chunks

    def search(self, query: str, top_k: int = 5) -> list[dict]:
        """检索与 query 最相似的 top_k 个文本块"""
        # 查询转向量
        query_vec = embed_text(query, self.api_key)

        # 从 SQLite 读所有向量，计算相似度
        rows = self.conn.execute(
            "SELECT id, source, heading, text, embedding FROM doc_chunks WHERE embedding IS NOT NULL"
        ).fetchall()

        if not rows:
            return []

        scored = []
        for row in rows:
            chunk_id, source, heading, text, emb_blob = row
            doc_vec = blob_to_vec(emb_blob)
            score = cosine_similarity(query_vec, doc_vec)
            scored.append({
                "id": chunk_id,
                "source": source,
                "heading": heading,
                "text": text,
                "score": round(score, 4),
            })

        # 按相似度排序，取 top_k
        scored.sort(key=lambda x: x["score"], reverse=True)
        return scored[:top_k]

    def get_stats(self) -> dict:
        """获取索引统计"""
        total = self.conn.execute("SELECT COUNT(*) FROM doc_chunks").fetchone()[0]
        with_emb = self.conn.execute(
            "SELECT COUNT(*) FROM doc_chunks WHERE embedding IS NOT NULL"
        ).fetchone()[0]
        sources = self.conn.execute(
            "SELECT source, COUNT(*) FROM doc_chunks GROUP BY source"
        ).fetchall()
        return {
            "total_chunks": total,
            "indexed_chunks": with_emb,
            "files": [{"source": s, "chunks": c} for s, c in sources],
        }

    def close(self):
        self.conn.close()


# ──────────────── HTTP 服务模式 ────────────────

def start_server(port: int = 8765, db_path: str = DB_PATH):
    """启动简单 HTTP 服务，供其他程序/AI 调用"""
    from http.server import HTTPServer, BaseHTTPRequestHandler
    from urllib.parse import urlparse, parse_qs

    retriever = DocRetriever(db_path)

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            parsed = urlparse(self.path)

            if parsed.path == "/search":
                params = parse_qs(parsed.query)
                q = params.get("q", [""])[0]
                top_k = int(params.get("top", ["5"])[0])

                if not q:
                    self._json_response({"error": "缺少参数 q"})
                    return

                try:
                    results = retriever.search(q, top_k=top_k)
                    self._json_response({"query": q, "count": len(results), "results": results})
                except Exception as e:
                    self._json_response({"error": str(e)}, status=500)

            elif parsed.path == "/stats":
                self._json_response(retriever.get_stats())

            else:
                self._json_response({
                    "service": "逐句文档向量检索",
                    "endpoints": {
                        "/search?q=关键词&top=5": "检索文档",
                        "/stats": "索引统计",
                    }
                })

        def _json_response(self, data, status=200):
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.end_headers()
            self.wfile.write(json.dumps(data, ensure_ascii=False, indent=2).encode())

        def log_message(self, format, *args):
            print(f"[{self.address_string()}] {args[0]}")

    server = HTTPServer(("127.0.0.1", port), Handler)
    print(f"文档检索服务已启动: http://127.0.0.1:{port}")
    print(f"  检索: http://127.0.0.1:{port}/search?q=静音预处理&top=5")
    print(f"  统计: http://127.0.0.1:{port}/stats")
    print("按 Ctrl+C 停止")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\n服务已停止")
        retriever.close()


# ──────────────── CLI ────────────────

def main():
    parser = argparse.ArgumentParser(
        description="逐句项目文档向量检索工具（火山方舟 doubao-embedding-vision）"
    )
    sub = parser.add_subparsers(dest="command")

    # index 子命令
    p_index = sub.add_parser("index", help="索引目录下的 .md 文件")
    p_index.add_argument("dir", help="文档目录路径")
    p_index.add_argument("--rebuild", action="store_true", help="清空旧索引重新建")
    p_index.add_argument("--db", default=DB_PATH, help="SQLite 数据库路径")

    # search 子命令
    p_search = sub.add_parser("search", help="检索文档")
    p_search.add_argument("query", help="检索问题")
    p_search.add_argument("--top", type=int, default=5, help="返回结果数（默认5）")
    p_search.add_argument("--json", action="store_true", help="JSON 格式输出")
    p_search.add_argument("--db", default=DB_PATH, help="SQLite 数据库路径")

    # stats 子命令
    p_stats = sub.add_parser("stats", help="查看索引统计")
    p_stats.add_argument("--db", default=DB_PATH, help="SQLite 数据库路径")

    # serve 子命令
    p_serve = sub.add_parser("serve", help="启动 HTTP 检索服务")
    p_serve.add_argument("--port", type=int, default=8765, help="端口号（默认8765）")
    p_serve.add_argument("--db", default=DB_PATH, help="SQLite 数据库路径")

    args = parser.parse_args()

    if args.command == "index":
        retriever = DocRetriever(args.db)
        retriever.index_directory(args.dir, rebuild=args.rebuild)
        retriever.close()

    elif args.command == "search":
        retriever = DocRetriever(args.db)
        results = retriever.search(args.query, top_k=args.top)

        if args.json:
            print(json.dumps({
                "query": args.query,
                "count": len(results),
                "results": results,
            }, ensure_ascii=False, indent=2))
        else:
            if not results:
                print("未找到相关内容。请先运行: python doc_retriever.py index ./docs")
            else:
                print(f"检索: {args.query}")
                print(f"找到 {len(results)} 条结果:\n")
                for i, r in enumerate(results, 1):
                    print(f"{'='*60}")
                    print(f"[{i}] 相似度: {r['score']} | 来源: {r['source']} | 标题: {r['heading'] or '(无)'}")
                    print(f"{'-'*60}")
                    print(r['text'])
                    print()
        retriever.close()

    elif args.command == "stats":
        retriever = DocRetriever(args.db)
        stats = retriever.get_stats()
        print(json.dumps(stats, ensure_ascii=False, indent=2))
        retriever.close()

    elif args.command == "serve":
        start_server(port=args.port, db_path=args.db)

    else:
        parser.print_help()


if __name__ == "__main__":
    main()
