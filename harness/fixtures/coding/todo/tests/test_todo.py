import io
import os
import tempfile
import unittest
from contextlib import redirect_stdout

from todo import TodoStore
from todo.cli import main


class TodoTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = os.path.join(self.dir.name, "todos.json")

    def tearDown(self):
        self.dir.cleanup()

    def test_add_and_list(self):
        store = TodoStore(self.path)
        store.add("write tests")
        self.assertEqual([item["title"] for item in TodoStore(self.path).list()], ["write tests"])

    def test_done_hides_from_default_list(self):
        store = TodoStore(self.path)
        first = store.add("a")
        store.add("b")
        store.done(first)
        self.assertEqual([item["title"] for item in store.list()], ["b"])
        self.assertEqual(len(store.list(include_done=True)), 2)

    def test_ids_are_unique_after_delete(self):
        store = TodoStore(self.path)
        store.add("a")
        store.add("b")
        store.delete(1)
        store.add("c")
        ids = [item["id"] for item in store.list(include_done=True)]
        self.assertEqual(len(ids), len(set(ids)))

    def test_cli_ls(self):
        main(["--file", self.path, "add", "buy milk"])
        out = io.StringIO()
        with redirect_stdout(out):
            main(["--file", self.path, "ls"])
        self.assertEqual(out.getvalue().strip(), "[ ] 1: buy milk")


if __name__ == "__main__":
    unittest.main()
