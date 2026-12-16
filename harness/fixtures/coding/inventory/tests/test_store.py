import unittest

from inventory import Item, Store
from inventory.report import format_price, format_report


class StoreTests(unittest.TestCase):
    def test_add_merges_quantities(self):
        store = Store()
        store.add(Item("A1", "Apple", 50, 3))
        store.add(Item("A1", "Apple", 50, 2))
        self.assertEqual(store.get("A1").qty, 5)

    def test_items_are_sorted_by_sku(self):
        store = Store()
        store.add(Item("B2", "Banana", 25, 1))
        store.add(Item("A1", "Apple", 50, 1))
        self.assertEqual([item.sku for item in store.items()], ["A1", "B2"])

    def test_report_lists_every_item(self):
        store = Store()
        store.add(Item("A1", "Apple", 50, 3))
        report = format_report(store)
        self.assertIn("A1", report)
        self.assertIn("Apple", report)


class PriceTests(unittest.TestCase):
    def test_format_price_pads_cents(self):
        self.assertEqual(format_price(1999), "19.99")
        self.assertEqual(format_price(105), "1.05")
        self.assertEqual(format_price(7), "0.07")


if __name__ == "__main__":
    unittest.main()
