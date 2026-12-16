"""A tiny arithmetic expression calculator."""

from .evaluate import evaluate
from .parser import parse
from .tokens import tokenize


def calc(expression: str):
    """Evaluates an arithmetic expression such as '2 * (3 + 4)'."""
    return evaluate(parse(tokenize(expression)))


__all__ = ["calc", "evaluate", "parse", "tokenize"]
