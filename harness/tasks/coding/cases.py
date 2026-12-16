"""Hidden tests for the coding suite: one class per task, run against the
agent's workspace (its folder is first on sys.path and is the cwd)."""

import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout


def run_module(*args):
    """Runs `python -m ...` in the workspace; returns (code, stdout, stderr)."""
    proc = subprocess.run(
        [sys.executable, "-m", *args], capture_output=True, text=True, timeout=60, cwd=os.getcwd()
    )
    return proc.returncode, proc.stdout, proc.stderr


class TempDir(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = os.path.join(self.dir.name, "data")

    def tearDown(self):
        self.dir.cleanup()


# --- inventory ---------------------------------------------------------------


class Case1001(unittest.TestCase):
    def test_prices(self):
        from inventory.report import format_price

        for cents, text in [(0, "0.00"), (5, "0.05"), (105, "1.05"), (1999, "19.99"), (100000, "1000.00")]:
            self.assertEqual(format_price(cents), text)

    def test_report_total(self):
        from inventory import Item, Store
        from inventory.report import format_report

        store = Store()
        store.add(Item("A1", "Apple", 105, 2))
        self.assertIn("TOTAL 2.10", format_report(store))


class Case1002(unittest.TestCase):
    def test_strictly_below(self):
        from inventory import Item, Store

        store = Store()
        store.add(Item("A", "a", 100, 2))
        store.add(Item("B", "b", 100, 3))
        store.add(Item("C", "c", 100, 5))
        self.assertEqual([item.sku for item in store.low_stock(3)], ["A"])
        self.assertEqual([item.sku for item in store.low_stock(6)], ["A", "B", "C"])
        self.assertEqual(store.low_stock(2), [])


class Case1003(TempDir):
    def test_default_is_no_discount(self):
        from inventory import Item

        self.assertEqual(Item("A", "a", 1000, 2).total_cents(), 2000)

    def test_discount_rounds_half_up(self):
        from inventory import Item

        self.assertEqual(Item("A", "a", 999, 1, discount_pct=10).total_cents(), 899)
        self.assertEqual(Item("A", "a", 5, 1, discount_pct=50).total_cents(), 3)
        self.assertEqual(Item("A", "a", 1000, 3, discount_pct=25).total_cents(), 2250)

    def test_store_keeps_the_discount(self):
        from inventory import Item, Store

        store = Store()
        store.add(Item("A", "a", 1000, 1, discount_pct=20))
        self.assertEqual(store.get("A").total_cents(), 800)

    def test_csv_round_trip(self):
        from inventory import Item, Store
        from inventory.csvio import load_csv, save_csv

        store = Store()
        store.add(Item("A", "a", 1000, 2, discount_pct=20))
        save_csv(store, self.path)
        loaded = load_csv(self.path).get("A")
        self.assertEqual(loaded.discount_pct, 20)
        self.assertEqual(loaded.total_cents(), 1600)

    def test_csv_without_the_column(self):
        from inventory.csvio import load_csv

        with open(self.path, "w", encoding="utf-8", newline="") as handle:
            handle.write("sku,name,price_cents,qty\nA,a,1000,2\n")
        self.assertEqual(load_csv(self.path).get("A").discount_pct, 0)


class Case1004(unittest.TestCase):
    def test_renamed(self):
        from inventory import Item, Store
        from inventory.report import format_report

        store = Store()
        store.add(Item("A", "a", 1234, 1))
        self.assertEqual(store.total_value_cents(), 1234)
        self.assertFalse(hasattr(Store, "value_cents"))
        self.assertIn("TOTAL 12.34", format_report(store))


class Case1005(unittest.TestCase):
    def test_answer(self):
        with open("answer.txt", encoding="utf-8-sig") as handle:
            self.assertEqual(handle.read().strip(), "inventory.report.format_price")


class Case1006(unittest.TestCase):
    def test_insufficient_stock(self):
        from inventory import Item, Store

        store = Store()
        store.add(Item("A", "a", 100, 2))
        with self.assertRaises(ValueError) as caught:
            store.remove("A", 3)
        self.assertIn("insufficient stock", str(caught.exception))
        self.assertEqual(store.get("A").qty, 2)

    def test_remove_everything(self):
        from inventory import Item, Store

        store = Store()
        store.add(Item("A", "a", 100, 2))
        store.remove("A", 2)
        self.assertEqual(store.get("A").qty, 0)

    def test_unknown_sku(self):
        from inventory import Store

        with self.assertRaises(KeyError):
            Store().remove("Z", 1)


# --- textkit -----------------------------------------------------------------


class Case1007(unittest.TestCase):
    def test_collapses(self):
        from textkit import slugify

        self.assertEqual(slugify("Hello,  World!"), "hello-world")
        self.assertEqual(slugify("--a__b--"), "a-b")
        self.assertEqual(slugify("Already-fine"), "already-fine")


class Case1008(unittest.TestCase):
    def test_ties_are_alphabetical(self):
        from textkit import top_words

        self.assertEqual(top_words("b a c b a", 2), [("a", 2), ("b", 2)])
        self.assertEqual(top_words("zeta alpha mid", 3), [("alpha", 1), ("mid", 1), ("zeta", 1)])
        self.assertEqual(top_words("x x y", 5), [("x", 2), ("y", 1)])


class Case1009(TempDir):
    def test_count_command(self):
        with open(self.path, "w", encoding="utf-8") as handle:
            handle.write("one two two\nthree")
        code, out, _ = run_module("textkit.cli", "count", self.path)
        self.assertEqual(code, 0)
        self.assertEqual(out.strip(), "words: 4")

    def test_main_returns_zero(self):
        from textkit.cli import main

        with open(self.path, "w", encoding="utf-8") as handle:
            handle.write("a b")
        out = io.StringIO()
        with redirect_stdout(out):
            self.assertEqual(main(["count", self.path]), 0)
        self.assertEqual(out.getvalue().strip(), "words: 2")


class Case1010(unittest.TestCase):
    def test_indent(self):
        from textkit import wrap

        self.assertEqual(wrap("a b c d", 5, indent="> "), ["> a b", "> c d"])
        self.assertEqual(wrap("abcdefgh x", 5, indent="  "), ["  abcdefgh", "  x"])

    def test_default_is_unchanged(self):
        from textkit import wrap

        self.assertEqual(wrap("one two three", 7), ["one two", "three"])

    def test_indent_too_wide(self):
        from textkit import wrap

        with self.assertRaises(ValueError):
            wrap("a", 3, indent="   ")


class Case1011(unittest.TestCase):
    def test_file_has_three_tests(self):
        with open(os.path.join("tests", "test_wrap.py"), encoding="utf-8") as handle:
            self.assertGreaterEqual(handle.read().count("def test_"), 3)


class Case1012(unittest.TestCase):
    def test_accents(self):
        from textkit import slugify

        self.assertEqual(slugify("Crème Brûlée"), "creme-brulee")
        self.assertEqual(slugify("Ångström"), "angstrom")
        self.assertEqual(slugify("naïve café"), "naive-cafe")
        self.assertEqual(slugify("Hello World"), "hello-world")


# --- minicalc ----------------------------------------------------------------


class Case1013(unittest.TestCase):
    def test_left_associative(self):
        from minicalc import calc

        self.assertEqual(calc("10 - 3 - 2"), 5)
        self.assertEqual(calc("1 - 2 + 3"), 2)
        self.assertEqual(calc("2 * 3 - 4 - 1"), 1)
        self.assertEqual(calc("(10 - 3) - 2"), 5)
        self.assertEqual(calc("1 + 2 + 3"), 6)


class Case1014(unittest.TestCase):
    def test_power(self):
        from minicalc import calc

        self.assertEqual(calc("2 ^ 3"), 8)
        self.assertEqual(calc("2 ^ 3 ^ 2"), 512)
        self.assertEqual(calc("2 * 3 ^ 2"), 18)
        self.assertEqual(calc("-2 ^ 2"), -4)
        self.assertEqual(calc("(-2) ^ 2"), 4)
        self.assertEqual(calc("2 ^ -1"), 0.5)


class Case1015(unittest.TestCase):
    def test_variables(self):
        from minicalc import calc

        self.assertEqual(calc("x * 2", {"x": 4}), 8)
        self.assertEqual(calc("rate_1 + 1", {"rate_1": 0.5}), 1.5)
        self.assertEqual(calc("1 + 2"), 3)

    def test_unknown_name(self):
        from minicalc import calc

        with self.assertRaises(NameError) as caught:
            calc("y + 1", {})
        self.assertIn("y", str(caught.exception))
        with self.assertRaises(NameError):
            calc("y + 1")


class Case1016(unittest.TestCase):
    def test_end_of_input(self):
        from minicalc import calc

        for text in ["2 +", "", "(1 + 2", "-"]:
            with self.assertRaises(SyntaxError, msg=text):
                calc(text)
        with self.assertRaises(SyntaxError) as caught:
            calc("2 +")
        self.assertIn("unexpected end of input", str(caught.exception))

    def test_other_errors_unchanged(self):
        from minicalc import calc

        with self.assertRaises(SyntaxError):
            calc("2 $ 3")
        with self.assertRaises(SyntaxError):
            calc("1 2")
        self.assertEqual(calc("(1 + 2) * 3"), 9)


class Case1017(unittest.TestCase):
    def test_min_max(self):
        from minicalc import calc

        self.assertEqual(calc("max(1, 5, 3)"), 5)
        self.assertEqual(calc("min(4, 2) + 1"), 3)
        self.assertEqual(calc("max(2 * 3, 4)"), 6)
        self.assertEqual(calc("min(7)"), 7)

    def test_errors(self):
        from minicalc import calc

        with self.assertRaises(SyntaxError):
            calc("max()")
        with self.assertRaises(NameError):
            calc("foo(1)")


class Case1018(unittest.TestCase):
    def test_main(self):
        code, out, _ = run_module("minicalc", "1 + 2")
        self.assertEqual((code, out.strip()), (0, "3"))
        code, out, _ = run_module("minicalc", "7 / 2")
        self.assertEqual((code, out.strip()), (0, "3.5"))

    def test_errors(self):
        code, _, err = run_module("minicalc", "1 / 0")
        self.assertEqual(code, 1)
        self.assertTrue(err.strip().startswith("error:"), err)
        code, _, err = run_module("minicalc", "2 $ 3")
        self.assertEqual(code, 1)
        self.assertTrue(err.strip().startswith("error:"), err)


# --- todo --------------------------------------------------------------------


def run_cli(args):
    from todo.cli import main

    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        try:
            code = main(args)
        except SystemExit as stop:
            code = stop.code
    return code, out.getvalue(), err.getvalue()


class Case1019(TempDir):
    def test_ids_never_reused(self):
        from todo import TodoStore

        store = TodoStore(self.path)
        store.add("a")
        store.add("b")
        store.delete(1)
        third = store.add("c")
        ids = [item["id"] for item in store.list(include_done=True)]
        self.assertEqual(len(ids), len(set(ids)))
        self.assertEqual(third, 3)
        reopened = TodoStore(self.path)
        fourth = reopened.add("d")
        self.assertNotIn(fourth, ids)


class Case1020(TempDir):
    def test_priorities(self):
        from todo import TodoStore

        store = TodoStore(self.path)
        a = store.add("a")
        b = store.add("b", priority="high")
        c = store.add("c", priority="low")
        d = store.add("d")
        self.assertEqual([item["id"] for item in store.list()], [b, a, d, c])
        self.assertEqual([item["id"] for item in TodoStore(self.path).list()], [b, a, d, c])
        with self.assertRaises(ValueError):
            store.add("e", priority="urgent")

    def test_old_files(self):
        from todo import TodoStore

        with open(self.path, "w", encoding="utf-8") as handle:
            json.dump([{"id": 1, "title": "old", "done": False}], handle)
        store = TodoStore(self.path)
        self.assertEqual(store.find(1)["priority"], "normal")
        new = store.add("new", priority="high")
        self.assertEqual([item["id"] for item in store.list()], [new, 1])

    def test_cli(self):
        run_cli(["--file", self.path, "add", "plain"])
        code, _, _ = run_cli(["--file", self.path, "add", "--priority", "high", "urgent thing"])
        self.assertEqual(code, 0)
        _, out, _ = run_cli(["--file", self.path, "ls"])
        self.assertEqual(out.strip().splitlines()[0], "[ ] 2: urgent thing")


class Case1021(TempDir):
    def test_edit(self):
        run_cli(["--file", self.path, "add", "old title"])
        code, _, _ = run_cli(["--file", self.path, "edit", "1", "new title"])
        self.assertEqual(code, 0)
        from todo import TodoStore

        self.assertEqual(TodoStore(self.path).find(1)["title"], "new title")

    def test_unknown_id(self):
        code, _, err = run_cli(["--file", self.path, "edit", "9", "x"])
        self.assertEqual(code, 1)
        self.assertIn("no todo 9", err)


class Case1022(TempDir):
    def test_empty_file(self):
        from todo import TodoStore

        for content in ["", "  \n"]:
            with open(self.path, "w", encoding="utf-8") as handle:
                handle.write(content)
            self.assertEqual(TodoStore(self.path).list(), [])

    def test_corrupt_file(self):
        from todo import TodoStore

        with open(self.path, "w", encoding="utf-8") as handle:
            handle.write("{not json")
        with self.assertRaises(ValueError) as caught:
            TodoStore(self.path)
        self.assertIn("corrupt todo file", str(caught.exception))
        self.assertIn(self.path, str(caught.exception))


class Case1023(TempDir):
    def test_persist_module(self):
        from todo import persist

        self.assertEqual(persist.load(self.path), [])
        items = [{"id": 1, "title": "a", "done": False}]
        persist.save(self.path, items)
        self.assertEqual(persist.load(self.path), items)

    def test_store_uses_it(self):
        from todo import TodoStore

        with open(os.path.join("todo", "store.py"), encoding="utf-8") as handle:
            source = handle.read()
        self.assertNotIn("json.load", source)
        self.assertNotIn("json.dump", source)
        store = TodoStore(self.path)
        store.add("a")
        self.assertEqual([item["title"] for item in TodoStore(self.path).list()], ["a"])


class Case1024(TempDir):
    def test_json_listing(self):
        run_cli(["--file", self.path, "add", "a"])
        run_cli(["--file", self.path, "add", "b"])
        run_cli(["--file", self.path, "done", "1"])
        code, out, _ = run_cli(["--file", self.path, "ls", "--json"])
        self.assertEqual(code, 0)
        self.assertEqual([item["title"] for item in json.loads(out)], ["b"])
        _, out, _ = run_cli(["--file", self.path, "ls", "--json", "--all"])
        listed = json.loads(out)
        self.assertEqual([item["id"] for item in listed], [1, 2])
        self.assertEqual(listed[0]["done"], True)

    def test_plain_listing_unchanged(self):
        run_cli(["--file", self.path, "add", "a"])
        _, out, _ = run_cli(["--file", self.path, "ls"])
        self.assertEqual(out.strip(), "[ ] 1: a")
