"""模型网关卡住时，别的接口照常响应。跑法：在 server/ 里 python -m unittest tests.test_llm_nonblocking（临时目录建库，不连外网）"""
import asyncio
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

os.environ.setdefault("BEAYY_DATA", tempfile.mkdtemp())
os.environ.setdefault("BEAYY_SYNC_DIR", os.environ["BEAYY_DATA"])
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import httpx  # noqa: E402
import syncapi  # noqa: E402
from fastapi import FastAPI  # noqa: E402


class Slow:
    status = 200

    def __enter__(self):
        time.sleep(1.5)
        return self

    def __exit__(self, *a):
        return False

    def read(self):
        return b'{"choices": [], "usage": {"total_tokens": 1}}'


class T(unittest.TestCase):
    def test_slow_model_does_not_block_others(self):
        syncapi.SYNC = Path(tempfile.mkdtemp())
        syncapi.DB = syncapi.SYNC / "t.db"
        syncapi.init()
        app = FastAPI()
        app.include_router(syncapi.router)

        async def run():
            async with httpx.AsyncClient(transport=httpx.ASGITransport(app=app), base_url="http://t") as c:
                t = time.monotonic()  # 从发模型请求前计时：卡住时连下面的 sleep 都回不来
                slow = asyncio.create_task(c.post("/v2/llm/chat/completions", json={"messages": [{"role": "user", "content": "x"}]}))
                await asyncio.sleep(0.2)
                r = await c.get("/v2/account")
                return time.monotonic() - t, r.status_code, (await slow).status_code

        with mock.patch.object(syncapi, "LLM_GATEWAY", "http://x"), mock.patch.object(syncapi, "LLM_KEY", "k"), \
                mock.patch.object(syncapi, "auth", lambda r: {"user": "a" * 24} if r.method == "POST" else None), \
                mock.patch.object(syncapi, "quota", lambda *a: {}), mock.patch.object(syncapi, "add_usage", lambda *a: None), \
                mock.patch.object(syncapi.urllib.request, "urlopen", lambda *a, **k: Slow()):
            waited, code, model = asyncio.run(run())
        self.assertEqual((code, model), (401, 200))
        self.assertLess(waited, 1)


if __name__ == "__main__":
    unittest.main()
