import unittest

from minicalc import calc


class CalcTests(unittest.TestCase):
    def test_precedence(self):
        self.assertEqual(calc("2 + 3 * 4"), 14)

    def test_parentheses(self):
        self.assertEqual(calc("(2 + 3) * 4"), 20)

    def test_unary_minus(self):
        self.assertEqual(calc("-3 + 5"), 2)

    def test_floats(self):
        self.assertAlmostEqual(calc("1.5 * 2"), 3.0)

    def test_subtraction_is_left_associative(self):
        self.assertEqual(calc("10 - 3 - 2"), 5)


if __name__ == "__main__":
    unittest.main()
