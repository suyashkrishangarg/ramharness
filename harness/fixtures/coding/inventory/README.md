# inventory

A small stock-keeping package.

- `inventory/models.py`: `Item` (SKU, name, price in cents, quantity).
- `inventory/store.py`: `Store`, which holds items by SKU.
- `inventory/report.py`: a text report of a store.
- `inventory/csvio.py`: load and save a store as CSV.

Run the tests from this folder:

```
python -m unittest discover -s tests
```
