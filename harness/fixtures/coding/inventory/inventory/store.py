from .models import Item


class Store:
    def __init__(self):
        self._items: dict[str, Item] = {}

    def add(self, item: Item) -> None:
        """Adds stock; an existing SKU gets its quantity increased."""
        existing = self._items.get(item.sku)
        if existing is None:
            self._items[item.sku] = Item(item.sku, item.name, item.price_cents, item.qty)
        else:
            existing.qty += item.qty

    def remove(self, sku: str, qty: int) -> None:
        """Takes `qty` units of `sku` out of stock."""
        item = self._items[sku]
        item.qty -= qty

    def get(self, sku: str) -> Item:
        return self._items[sku]

    def items(self) -> list[Item]:
        return sorted(self._items.values(), key=lambda item: item.sku)

    def low_stock(self, threshold: int) -> list[Item]:
        """Items whose quantity is strictly below `threshold`."""
        return [item for item in self.items() if item.qty <= threshold]

    def value_cents(self) -> int:
        """Value of all stock, in cents."""
        return sum(item.total_cents() for item in self._items.values())
