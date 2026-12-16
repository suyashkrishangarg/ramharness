import csv

from .models import Item
from .store import Store

FIELDS = ["sku", "name", "price_cents", "qty"]


def load_csv(path) -> Store:
    store = Store()
    with open(path, newline="", encoding="utf-8") as handle:
        for row in csv.DictReader(handle):
            store.add(Item(row["sku"], row["name"], int(row["price_cents"]), int(row["qty"])))
    return store


def save_csv(store: Store, path) -> None:
    with open(path, "w", newline="", encoding="utf-8") as handle:
        writer = csv.DictWriter(handle, fieldnames=FIELDS)
        writer.writeheader()
        for item in store.items():
            writer.writerow(
                {
                    "sku": item.sku,
                    "name": item.name,
                    "price_cents": item.price_cents,
                    "qty": item.qty,
                }
            )
