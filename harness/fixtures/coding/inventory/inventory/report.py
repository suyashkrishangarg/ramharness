from .store import Store


def format_price(cents: int) -> str:
    """Formats a cents amount as dollars, e.g. 1999 -> '19.99'."""
    return f"{cents // 100}.{cents % 100}"


def format_report(store: Store) -> str:
    lines = [f"{'SKU':<8}{'NAME':<20}{'QTY':>5}{'PRICE':>10}"]
    for item in store.items():
        price = format_price(item.price_cents)
        lines.append(f"{item.sku:<8}{item.name:<20}{item.qty:>5}{price:>10}")
    lines.append(f"TOTAL {format_price(store.value_cents())}")
    return "\n".join(lines)
