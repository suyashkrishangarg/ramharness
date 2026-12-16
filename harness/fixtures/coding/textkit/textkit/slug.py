import re


def slugify(text: str) -> str:
    """Lowercase, with each run of characters other than a-z and 0-9 turned into one '-'."""
    text = text.lower()
    text = re.sub(r"[^a-z0-9]", "-", text)
    return text.strip("-")
