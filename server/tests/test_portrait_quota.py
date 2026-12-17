"""画像额度：按账号另设上限、到期恢复、历史期走补历史。跑法：在 server/ 里 python -m unittest tests.test_portrait_quota（临时目录建库，不碰真实数据）"""
import os
import sys
import tempfile
import unittest
from datetime import date
from pathlib import Path

os.environ["BEAYY_DATA"] = os.environ["BEAYY_SYNC_DIR"] = tempfile.mkdtemp()
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import admin  # noqa: E402
import syncapi  # noqa: E402

A, B = "a" * 24, "b" * 24


class T(unittest.TestCase):
    def setUp(self):
        syncapi.SYNC = Path(tempfile.mkdtemp())
        syncapi.DB = syncapi.SYNC / "t.db"
        syncapi.init()
        self.c = syncapi.db()
        for u in (A, B):
            self.c.execute("INSERT INTO users (user, email, token_hash, created, llm_plan, llm_quota) VALUES (?, ?, ?, 0, 'official', 50000)", (u, u[0] + "@example.com", u)) \
                if "token_hash" in {r["name"] for r in self.c.execute("PRAGMA table_info(users)")} else \
                self.c.execute("INSERT INTO users (user, email, created, llm_plan, llm_quota) VALUES (?, ?, 0, 'official', 50000)", (u, u[0] + "@example.com"))
            syncapi.add_usage(u, "portrait", 199_000)

    def test_cap_is_per_account_and_expires(self):
        self.assertEqual(syncapi.quota(A, "portrait", 5000)["status"], 429)
        admin.set_portrait_cap(self.c, A, 600_000, "2099-12-31")
        self.assertEqual(syncapi.quota(A, "portrait", 5000)["quota"], 600_000)
        self.assertEqual(syncapi.services(self.c, A)["portrait"]["quota"], 600_000)
        self.assertEqual(syncapi.quota(B, "portrait", 5000)["status"], 429)
        self.assertEqual(syncapi.portrait_cap(self.c, B), 200_000)
        admin.set_portrait_cap(self.c, A, 600_000, "2020-12-31")
        self.assertEqual(syncapi.portrait_cap(self.c, A), 200_000)

    def test_service_follows_the_period(self):
        t = date(2026, 12, 17)
        for key, past in (("2026-12", False), ("2026-11", False), ("2026-09", True), ("2025", False), ("2024", True), ("2026-W50", False), ("2026-W49", True), ("x", None), (None, None), ("2026-W99", None)):
            self.assertEqual(syncapi.past_period(key, t), past, key)
        self.assertEqual(syncapi.service_of({"kind": "portrait", "period": "2020-01"}), "portrait_backfill")
        self.assertEqual(syncapi.service_of({"kind": "portrait_backfill", "period": "2099"}), "portrait")
        self.assertEqual(syncapi.service_of({"kind": "portrait_backfill"}), "portrait_backfill")
        self.assertEqual(syncapi.service_of({"kind": "segment", "period": "2020-01"}), "llm")


if __name__ == "__main__":
    unittest.main()
