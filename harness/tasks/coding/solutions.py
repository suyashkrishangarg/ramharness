"""Reference solutions for the coding suite, used only by selftest.py to prove
that every task is solvable and that the verifier accepts a correct answer.
Never copied into an agent's workspace."""

from pathlib import Path


def sub(ws: Path, rel: str, old: str, new: str) -> None:
    path = ws / rel
    text = path.read_text(encoding="utf-8")
    assert old in text, f"{rel}: {old!r} not found"
    path.write_text(text.replace(old, new, 1), encoding="utf-8")


def put(ws: Path, rel: str, text: str) -> None:
    path = ws / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


# --- inventory ---------------------------------------------------------------


def s1001(ws):
    sub(ws, "inventory/report.py", '{cents % 100}"', '{cents % 100:02d}"')


def s1002(ws):
    sub(ws, "inventory/store.py", "item.qty <= threshold", "item.qty < threshold")


def s1003(ws):
    sub(ws, "inventory/models.py", "    qty: int = 0\n", "    qty: int = 0\n    discount_pct: int = 0\n")
    sub(
        ws,
        "inventory/models.py",
        "return self.price_cents * self.qty",
        "return (self.price_cents * self.qty * (100 - self.discount_pct) + 50) // 100",
    )
    sub(
        ws,
        "inventory/store.py",
        "Item(item.sku, item.name, item.price_cents, item.qty)",
        "Item(item.sku, item.name, item.price_cents, item.qty, item.discount_pct)",
    )
    sub(ws, "inventory/csvio.py", '"qty"]', '"qty", "discount_pct"]')
    sub(ws, "inventory/csvio.py", 'int(row["qty"])))', 'int(row["qty"]), int(row.get("discount_pct") or 0)))')
    sub(ws, "inventory/csvio.py", '"qty": item.qty,', '"qty": item.qty,\n                    "discount_pct": item.discount_pct,')


def s1004(ws):
    sub(ws, "inventory/store.py", "def value_cents", "def total_value_cents")
    sub(ws, "inventory/report.py", "store.value_cents()", "store.total_value_cents()")


def s1005(ws):
    put(ws, "answer.txt", "inventory.report.format_price\n")


def s1006(ws):
    sub(
        ws,
        "inventory/store.py",
        "        item = self._items[sku]\n        item.qty -= qty",
        '        item = self._items[sku]\n        if qty > item.qty:\n            raise ValueError("insufficient stock")\n        item.qty -= qty',
    )


# --- textkit -----------------------------------------------------------------


def s1007(ws):
    sub(ws, "textkit/slug.py", 'r"[^a-z0-9]"', 'r"[^a-z0-9]+"')


def s1008(ws):
    sub(
        ws,
        "textkit/stats.py",
        "return Counter(words(text)).most_common(n)",
        "counts = Counter(words(text))\n    return sorted(counts.items(), key=lambda pair: (-pair[1], pair[0]))[:n]",
    )


def s1009(ws):
    sub(ws, "textkit/cli.py", "from .slug import slugify", "from .slug import slugify\nfrom .stats import word_count")
    sub(
        ws,
        "textkit/cli.py",
        "    args = parser.parse_args(argv)",
        '    count = sub.add_parser("count")\n    count.add_argument("file")\n    args = parser.parse_args(argv)',
    )
    sub(
        ws,
        "textkit/cli.py",
        "    return 0\n",
        '    elif args.command == "count":\n        with open(args.file, encoding="utf-8") as handle:\n            print(f"words: {word_count(handle.read())}")\n    return 0\n',
    )


def s1010(ws):
    put(
        ws,
        "textkit/wrap.py",
        '''def wrap(text: str, width: int, indent: str = "") -> list[str]:
    """Greedy word wrap. A word longer than `width` gets a line of its own."""
    if width < 1:
        raise ValueError("width must be at least 1")
    if len(indent) >= width:
        raise ValueError("indent must be shorter than width")
    room = width - len(indent)
    lines: list[str] = []
    current = ""
    for word in text.split():
        if not current:
            current = word
        elif len(current) + 1 + len(word) <= room:
            current += " " + word
        else:
            lines.append(indent + current)
            current = word
    if current:
        lines.append(indent + current)
    return lines
''',
    )


def s1011(ws):
    put(
        ws,
        "tests/test_wrap.py",
        '''import unittest

from textkit import wrap


class WrapTests(unittest.TestCase):
    def test_empty(self):
        self.assertEqual(wrap("", 5), [])

    def test_exact_width(self):
        self.assertEqual(wrap("ab cd", 5), ["ab cd"])

    def test_long_word(self):
        self.assertEqual(wrap("ab verylongword", 5), ["ab", "verylongword"])
''',
    )


def s1012(ws):
    sub(ws, "textkit/slug.py", "import re\n", "import re\nimport unicodedata\n")
    sub(
        ws,
        "textkit/slug.py",
        "    text = text.lower()",
        '    text = unicodedata.normalize("NFKD", text).encode("ascii", "ignore").decode("ascii")\n    text = text.lower()',
    )


# --- minicalc ----------------------------------------------------------------

EXPR_FIXED = """    def expr(self):
        node = self.term()
        while self.peek() in (("op", "+"), ("op", "-")):
            op = self.take()[1]
            node = (op, node, self.term())
        return node
"""
EXPR_BROKEN = """    def expr(self):
        left = self.term()
        token = self.peek()
        if token in (("op", "+"), ("op", "-")):
            self.take()
            return (token[1], left, self.expr())
        return left
"""


def s1013(ws):
    sub(ws, "minicalc/parser.py", EXPR_BROKEN, EXPR_FIXED)


def s1014(ws):
    sub(ws, "minicalc/tokens.py", 'OPERATORS = "+-*/()"', 'OPERATORS = "+-*/()^"')
    sub(
        ws,
        "minicalc/parser.py",
        "            return (\"neg\", self.unary())\n        return self.atom()",
        "            return (\"neg\", self.unary())\n        return self.power()\n\n"
        "    def power(self):\n        base = self.atom()\n        if self.peek() == (\"op\", \"^\"):\n"
        "            self.take()\n            return (\"^\", base, self.unary())\n        return base",
    )
    sub(ws, "minicalc/evaluate.py", '    if kind == "/":', '    if kind == "^":\n        return left**right\n    if kind == "/":')


IDENT_TOKENS = """        elif ch.isalpha() or ch == "_":
            j = i
            while j < len(text) and (text[j].isalnum() or text[j] == "_"):
                j += 1
            tokens.append(("name", text[i:j]))
            i = j
        elif ch in OPERATORS:"""


def s1015(ws):
    sub(ws, "minicalc/tokens.py", "        elif ch in OPERATORS:", IDENT_TOKENS)
    sub(ws, "minicalc/parser.py", '        if token[0] == "num":', '        if token[0] == "name":\n            return ("var", token[1])\n        if token[0] == "num":')
    sub(
        ws,
        "minicalc/evaluate.py",
        "def evaluate(node):\n",
        "def evaluate(node, env=None):\n",
    )
    sub(
        ws,
        "minicalc/evaluate.py",
        '    if kind == "num":\n        return node[1]\n',
        '    if kind == "num":\n        return node[1]\n    if kind == "var":\n        if not env or node[1] not in env:\n'
        '            raise NameError(f"unknown name {node[1]!r}")\n        return env[node[1]]\n',
    )
    sub(ws, "minicalc/evaluate.py", "return -evaluate(node[1])", "return -evaluate(node[1], env)")
    sub(ws, "minicalc/evaluate.py", "evaluate(node[1]), evaluate(node[2])", "evaluate(node[1], env), evaluate(node[2], env)")
    sub(ws, "minicalc/__init__.py", "def calc(expression: str):", "def calc(expression: str, env=None):")
    sub(ws, "minicalc/__init__.py", "return evaluate(parse(tokenize(expression)))", "return evaluate(parse(tokenize(expression)), env)")


def s1016(ws):
    sub(
        ws,
        "minicalc/parser.py",
        "    def take(self):\n        token = self.tokens[self.pos]",
        '    def take(self):\n        if self.pos >= len(self.tokens):\n            raise SyntaxError("unexpected end of input")\n        token = self.tokens[self.pos]',
    )


def s1017(ws):
    sub(ws, "minicalc/tokens.py", 'OPERATORS = "+-*/()"', 'OPERATORS = "+-*/(),"')
    sub(ws, "minicalc/tokens.py", "        elif ch in OPERATORS:", IDENT_TOKENS)
    sub(
        ws,
        "minicalc/parser.py",
        '        if token[0] == "num":',
        '        if token[0] == "name":\n'
        "            if self.take() != (\"op\", \"(\"):\n                raise SyntaxError(\"expected '(' after a function name\")\n"
        "            args = []\n"
        "            if self.peek() == (\"op\", \")\"):\n                raise SyntaxError(\"a function needs at least one argument\")\n"
        "            while True:\n                args.append(self.expr())\n"
        "                token2 = self.take()\n                if token2 == (\"op\", \")\"):\n                    break\n"
        "                if token2 != (\"op\", \",\"):\n                    raise SyntaxError(\"expected ',' or ')'\")\n"
        '            return ("call", token[1], args)\n'
        '        if token[0] == "num":',
    )
    sub(
        ws,
        "minicalc/evaluate.py",
        '    if kind == "neg":',
        '    if kind == "call":\n        functions = {"min": min, "max": max}\n'
        '        if node[1] not in functions:\n            raise NameError(f"unknown function {node[1]!r}")\n'
        '        return functions[node[1]](evaluate(arg) for arg in node[2])\n    if kind == "neg":',
    )


def s1018(ws):
    put(
        ws,
        "minicalc/__main__.py",
        '''import sys

from . import calc


def main() -> int:
    try:
        print(calc(sys.argv[1]))
    except (SyntaxError, ZeroDivisionError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


sys.exit(main())
''',
    )


# --- todo --------------------------------------------------------------------


def s1019(ws):
    sub(
        ws,
        "todo/store.py",
        "todo_id = len(self.items) + 1",
        'todo_id = max((item["id"] for item in self.items), default=0) + 1',
    )


def s1020(ws):
    sub(ws, "todo/store.py", "import os\n", 'import os\n\nPRIORITIES = {"high": 0, "normal": 1, "low": 2}\n')
    sub(
        ws,
        "todo/store.py",
        "        with open(self.path, encoding=\"utf-8\") as handle:\n            return json.load(handle)",
        "        with open(self.path, encoding=\"utf-8\") as handle:\n            items = json.load(handle)\n"
        '        for item in items:\n            item.setdefault("priority", "normal")\n        return items',
    )
    sub(
        ws,
        "todo/store.py",
        "    def add(self, title):\n        todo_id = len(self.items) + 1\n        self.items.append({\"id\": todo_id, \"title\": title, \"done\": False})",
        '    def add(self, title, priority="normal"):\n        if priority not in PRIORITIES:\n            raise ValueError(f"unknown priority {priority!r}")\n'
        "        todo_id = len(self.items) + 1\n"
        '        self.items.append({"id": todo_id, "title": title, "done": False, "priority": priority})',
    )
    sub(
        ws,
        "todo/store.py",
        '        return [item for item in self.items if include_done or not item["done"]]',
        '        listed = [item for item in self.items if include_done or not item["done"]]\n'
        '        return sorted(listed, key=lambda item: (PRIORITIES[item["priority"]], item["id"]))',
    )
    sub(
        ws,
        "todo/cli.py",
        '    add.add_argument("title")',
        '    add.add_argument("title")\n    add.add_argument("--priority", choices=["low", "normal", "high"], default="normal")',
    )
    sub(ws, "todo/cli.py", "print(store.add(args.title))", "print(store.add(args.title, priority=args.priority))")


def s1021(ws):
    sub(
        ws,
        "todo/cli.py",
        "    args = parser.parse_args(argv)",
        '    edit = sub.add_parser("edit", help="change a title")\n    edit.add_argument("id", type=int)\n    edit.add_argument("title")\n    args = parser.parse_args(argv)',
    )
    sub(
        ws,
        "todo/cli.py",
        '    elif args.command == "ls":',
        '    elif args.command == "edit":\n        try:\n            store.find(args.id)["title"] = args.title\n'
        "        except KeyError:\n            print(f\"no todo {args.id}\", file=sys.stderr)\n            return 1\n"
        "        store.save()\n"
        '    elif args.command == "ls":',
    )


def s1022(ws):
    sub(
        ws,
        "todo/store.py",
        "        with open(self.path, encoding=\"utf-8\") as handle:\n            return json.load(handle)",
        "        with open(self.path, encoding=\"utf-8\") as handle:\n            text = handle.read()\n"
        "        if not text.strip():\n            return []\n        try:\n            return json.loads(text)\n"
        "        except json.JSONDecodeError:\n            raise ValueError(f\"corrupt todo file: {self.path}\") from None",
    )


def s1023(ws):
    put(
        ws,
        "todo/persist.py",
        '''import json
import os


def load(path):
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def save(path, items):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(items, handle, indent=2)
''',
    )
    sub(ws, "todo/store.py", "import json\nimport os\n", "from . import persist\n")
    sub(
        ws,
        "todo/store.py",
        "        if not os.path.exists(self.path):\n            return []\n        with open(self.path, encoding=\"utf-8\") as handle:\n            return json.load(handle)",
        "        return persist.load(self.path)",
    )
    sub(
        ws,
        "todo/store.py",
        "        with open(self.path, \"w\", encoding=\"utf-8\") as handle:\n            json.dump(self.items, handle, indent=2)",
        "        persist.save(self.path, self.items)",
    )


def s1024(ws):
    sub(ws, "todo/cli.py", "import argparse\n", "import argparse\nimport json\n")
    sub(ws, "todo/cli.py", '    ls.add_argument("--all"', '    ls.add_argument("--json", action="store_true")\n    ls.add_argument("--all"')
    sub(
        ws,
        "todo/cli.py",
        "        for item in store.list(include_done=args.all):",
        "        if args.json:\n            print(json.dumps(store.list(include_done=args.all)))\n            return 0\n"
        "        for item in store.list(include_done=args.all):",
    )


SOLUTIONS = {name[1:]: fn for name, fn in globals().items() if name.startswith("s1") and callable(fn)}
