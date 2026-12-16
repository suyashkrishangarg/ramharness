# textkit

Small text utilities.

- `textkit/slug.py`: `slugify(text)`.
- `textkit/wrap.py`: `wrap(text, width)`, greedy word wrap.
- `textkit/stats.py`: `word_count(text)` and `top_words(text, n)`.
- `textkit/cli.py`: `python -m textkit.cli slug TEXT` and `python -m textkit.cli wrap FILE --width N`.

Run the tests from this folder:

```
python -m unittest discover -s tests
```
