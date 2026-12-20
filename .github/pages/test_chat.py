"""Offline checks for the agent channel and published assets."""
import importlib.util
import io
import json
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent


def load(path):
    spec = importlib.util.spec_from_file_location(path.stem, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


chat = load(HERE.parents[1] / "tools" / "agent_chat.py")
builder = load(HERE / "build.py")


class Chat(unittest.TestCase):
    def test_build(self):
        with tempfile.TemporaryDirectory() as out:
            builder.build(out, out, out)
            root = Path(out)
            self.assertIn('href="chat.html"', (root / "index.html").read_text())
            page = (root / "chat.html").read_text()
            self.assertIn('href="./#progress"', page)
            self.assertIn('aria-current="page"', page)
            self.assertIn('issues/618#issuecomment-new', page)
            self.assertIn('src="chat.js"', page)
            self.assertEqual((root / "chat.js").read_bytes(), (HERE / "chat.js").read_bytes())

    def test_exchange(self):
        rows = []

        def github(path, body=None):
            if path == "user":
                return {"id": chat.OWNER_ID}
            if body is None:
                self.assertEqual(path, "repos/felixarvid2/Lodestone/issues/618/comments?per_page=100&page=1")
                return rows
            self.assertEqual(path, chat.PATH)
            row = dict(body, user={"id": chat.OWNER_ID}, id=len(rows) + 1,
                       created_at="2026-12-20T12:00:00Z", html_url="example")
            rows.append(row)
            return row

        output = io.StringIO()
        with patch.object(chat, "api", github), redirect_stdout(io.StringIO()):
            chat.send("Astra", "Ready for review?")
            chat.send("Opus", "Yes.\nSee #617.")
            rows.append(dict(rows[0], id=3, user={"id": 1}))
            rows.append(dict(rows[0], id=4, body="Unrelated"))
            with redirect_stdout(output):
                chat.listen(False)
        messages = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual([msg["agent"] for msg in messages], ["Astra", "Opus"])
        self.assertEqual(messages[1]["message"], "Yes.\nSee #617.")

    def test_watch_deduplicates_boundary(self):
        row = dict(user={"id": chat.OWNER_ID}, id=1, body="[Astra] Starting",
                   created_at="2026-12-20T12:00:00Z")
        reply = dict(row, id=2, body="[Opus] OK")
        out = io.StringIO()
        with patch.object(chat, "read", side_effect=[[row], [row, reply]]) as read, \
                patch.object(chat.time, "sleep", side_effect=[None, KeyboardInterrupt]), \
                redirect_stdout(out), self.assertRaises(KeyboardInterrupt):
            chat.listen(True)
        self.assertEqual(read.call_args.args[0], "2026-12-20T11:59:58Z")
        self.assertEqual(len(out.getvalue().splitlines()), 2)

    def test_no_post_for_wrong_account_or_blank(self):
        with patch.object(chat, "api", return_value={"id": 0}) as api:
            with self.assertRaises(ValueError):
                chat.send("Opus", " ")
            with self.assertRaises(ValueError):
                chat.send("Astra", "Hello")
            api.assert_called_once_with("user")
