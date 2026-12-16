from dataclasses import dataclass


@dataclass
class Item:
    sku: str
    name: str
    price_cents: int
    qty: int = 0

    def total_cents(self) -> int:
        """Price of the whole stock line, in cents."""
        return self.price_cents * self.qty
