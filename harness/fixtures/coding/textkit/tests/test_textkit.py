import unittest

from textkit import slugify, word_count, wrap


class SlugTests(unittest.TestCase):
    def test_slugify_basic(self):
        self.assertEqual(slugify("Hello World"), "hello-world")

    def test_slugify_collapses_separators(self):
        self.assertEqual(slugify("Hello,  World!"), "hello-world")


class WrapTests(unittest.TestCase):
    def test_wrap_basic(self):
        self.assertEqual(wrap("one two three", 7), ["one two", "three"])


class StatsTests(unittest.TestCase):
    def test_word_count(self):
        self.assertEqual(word_count("It's a test."), 3)


if __name__ == "__main__":
    unittest.main()
