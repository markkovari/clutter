"""
Clutter embedder — post-agent hook service.

Subscribes to NATS subject: agent.*.conversation
For each message:
  1. Chunks the conversation turn
  2. Embeds via Ollama (nomic-embed-text) or OpenAI fallback
  3. Writes vector + text to SurrealDB knowledge table

Run: python embedder.py
Env: NATS_URL, SURREAL_URL, SURREAL_USER, SURREAL_PASS,
     EMBEDDING_BACKEND (ollama|openai, default: ollama)
     OLLAMA_URL (default: http://ollama:11434)
     OPENAI_API_KEY (fallback if ollama unavailable)
"""

import asyncio
import json
import logging
import os
import sys
import textwrap
from typing import Optional

import nats
import httpx
from surrealdb import Surreal

logging.basicConfig(
    level=logging.INFO,
    format="%(asctime)s [embedder] %(levelname)s %(message)s",
)
log = logging.getLogger(__name__)

NATS_URL = os.environ.get("NATS_URL", "nats://localhost:4222")
SURREAL_URL = os.environ.get("SURREAL_URL", "ws://localhost:8000")
SURREAL_USER = os.environ.get("SURREAL_USER", "root")
SURREAL_PASS = os.environ.get("SURREAL_PASS", "root")
EMBEDDING_BACKEND = os.environ.get("EMBEDDING_BACKEND", "ollama")
OLLAMA_URL = os.environ.get("OLLAMA_URL", "http://ollama:11434")
CHUNK_SIZE = int(os.environ.get("CHUNK_SIZE", "512"))   # chars per chunk
CHUNK_OVERLAP = int(os.environ.get("CHUNK_OVERLAP", "64"))


# ── Chunking ──────────────────────────────────────────────────────────────────

def chunk_text(text: str) -> list[str]:
    """Split text into overlapping chunks."""
    if len(text) <= CHUNK_SIZE:
        return [text]
    chunks = []
    start = 0
    while start < len(text):
        end = start + CHUNK_SIZE
        chunks.append(text[start:end])
        start += CHUNK_SIZE - CHUNK_OVERLAP
    return chunks


# ── Embedding backends ────────────────────────────────────────────────────────

async def embed_ollama(text: str, client: httpx.AsyncClient) -> Optional[list[float]]:
    try:
        resp = await client.post(
            f"{OLLAMA_URL}/api/embeddings",
            json={"model": "nomic-embed-text", "prompt": text},
            timeout=30,
        )
        resp.raise_for_status()
        return resp.json()["embedding"]
    except Exception as e:
        log.warning("Ollama embedding failed: %s", e)
        return None


async def embed_openai(text: str, client: httpx.AsyncClient) -> Optional[list[float]]:
    api_key = os.environ.get("OPENAI_API_KEY", "")
    if not api_key:
        return None
    try:
        resp = await client.post(
            "https://api.openai.com/v1/embeddings",
            headers={"Authorization": f"Bearer {api_key}"},
            json={"model": "text-embedding-3-small", "input": text},
            timeout=30,
        )
        resp.raise_for_status()
        return resp.json()["data"][0]["embedding"]
    except Exception as e:
        log.warning("OpenAI embedding failed: %s", e)
        return None


async def embed(text: str, http: httpx.AsyncClient) -> Optional[list[float]]:
    if EMBEDDING_BACKEND == "ollama":
        vec = await embed_ollama(text, http)
        if vec:
            return vec
        log.info("Falling back to OpenAI embedding")
        return await embed_openai(text, http)
    else:
        return await embed_openai(text, http)


# ── SurrealDB writer ──────────────────────────────────────────────────────────

async def write_knowledge(
    db: Surreal,
    agent_id: str,
    task_id: str,
    role: str,
    chunk: str,
    vector: Optional[list[float]],
    tags: list[str],
):
    record = {
        "content": chunk,
        "source": task_id,
        "agent_id": agent_id,
        "role": role,
        "tags": tags,
    }
    if vector:
        record["embedding"] = vector

    await db.query(
        """
        CREATE knowledge SET
            content = $content,
            source = $source,
            agent_id = $agent_id,
            role = $role,
            tags = $tags,
            embedding = $embedding,
            created_at = time::now()
        """,
        {
            "content": record["content"],
            "source": record["source"],
            "agent_id": record["agent_id"],
            "role": record["role"],
            "tags": record["tags"],
            "embedding": record.get("embedding"),
        },
    )


# ── Message handler ───────────────────────────────────────────────────────────

async def handle_message(msg, db: Surreal, http: httpx.AsyncClient):
    try:
        data = json.loads(msg.data.decode())
    except json.JSONDecodeError as e:
        log.warning("Bad JSON from NATS: %s", e)
        return

    agent_id = data.get("agent_id", "unknown")
    task_id = data.get("task_id", "unknown")
    role = data.get("role", "unknown")
    content = data.get("content", "")

    if not content:
        return

    tags = ["conversation", role, agent_id]
    chunks = chunk_text(content)

    log.info(
        "Embedding %d chunk(s) from agent=%s task=%s role=%s",
        len(chunks), agent_id, task_id, role,
    )

    for chunk in chunks:
        vector = await embed(chunk, http)
        await write_knowledge(db, agent_id, task_id, role, chunk, vector, tags)

    log.info("Stored %d chunks for agent=%s", len(chunks), agent_id)


# ── Main ──────────────────────────────────────────────────────────────────────

async def main():
    log.info("Connecting to NATS at %s", NATS_URL)
    nc = await nats.connect(NATS_URL)
    log.info("Connected to NATS")

    log.info("Connecting to SurrealDB at %s", SURREAL_URL)
    db = Surreal(SURREAL_URL)
    await db.connect()
    await db.signin({"user": SURREAL_USER, "pass": SURREAL_PASS})
    await db.use("clutter", "clutter")

    # Ensure the knowledge table has the embedding field
    await db.query("""
        DEFINE TABLE IF NOT EXISTS knowledge SCHEMAFULL;
        DEFINE FIELD IF NOT EXISTS content ON knowledge TYPE string;
        DEFINE FIELD IF NOT EXISTS source ON knowledge TYPE string;
        DEFINE FIELD IF NOT EXISTS agent_id ON knowledge TYPE string;
        DEFINE FIELD IF NOT EXISTS role ON knowledge TYPE string;
        DEFINE FIELD IF NOT EXISTS tags ON knowledge TYPE array;
        DEFINE FIELD IF NOT EXISTS embedding ON knowledge TYPE option<array>;
        DEFINE FIELD IF NOT EXISTS created_at ON knowledge TYPE datetime;
    """)
    log.info("Schema ready")

    async with httpx.AsyncClient() as http:
        sub = await nc.subscribe("agent.*.conversation")
        log.info("Subscribed to agent.*.conversation")

        async for msg in sub.messages:
            await handle_message(msg, db, http)


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        log.info("Embedder stopped")
        sys.exit(0)
