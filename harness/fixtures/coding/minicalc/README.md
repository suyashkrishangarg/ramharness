# minicalc

A tiny arithmetic expression calculator: `calc("2 * (3 + 4)")` returns 14.

- `minicalc/tokens.py`: `tokenize(text)` into number and operator tokens.
- `minicalc/parser.py`: a recursive-descent parser producing tuple nodes.
- `minicalc/evaluate.py`: `evaluate(node)`.
- `minicalc/__init__.py`: `calc(expression)`.

Run the tests from this folder:

```
python -m unittest discover -s tests
```
