# todo

A todo list kept in a JSON file.

- `todo/store.py`: `TodoStore(path)` with `add`, `find`, `done`, `delete` and `list`.
- `todo/cli.py`: `python -m todo.cli [--file FILE] add TITLE | done ID | rm ID | ls [--all]`.

Run the tests from this folder:

```
python -m unittest discover -s tests
```
