OPERATORS = "+-*/()"


def tokenize(text: str) -> list[tuple[str, object]]:
    """Splits an expression into ('num', value) and ('op', char) tokens."""
    tokens: list[tuple[str, object]] = []
    i = 0
    while i < len(text):
        ch = text[i]
        if ch.isspace():
            i += 1
        elif ch.isdigit() or ch == ".":
            j = i
            while j < len(text) and (text[j].isdigit() or text[j] == "."):
                j += 1
            literal = text[i:j]
            tokens.append(("num", float(literal) if "." in literal else int(literal)))
            i = j
        elif ch in OPERATORS:
            tokens.append(("op", ch))
            i += 1
        else:
            raise SyntaxError(f"unexpected character {ch!r}")
    return tokens
