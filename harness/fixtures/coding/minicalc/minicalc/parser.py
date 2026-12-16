"""Recursive-descent parser. Nodes are tuples:

    ("num", value)          a number
    ("neg", node)           unary minus
    (op, left, right)       a binary operator: "+", "-", "*" or "/"
"""


class Parser:
    def __init__(self, tokens):
        self.tokens = tokens
        self.pos = 0

    def peek(self):
        return self.tokens[self.pos] if self.pos < len(self.tokens) else None

    def take(self):
        token = self.tokens[self.pos]
        self.pos += 1
        return token

    def parse(self):
        node = self.expr()
        if self.peek() is not None:
            raise SyntaxError(f"unexpected token {self.peek()[1]!r}")
        return node

    def expr(self):
        left = self.term()
        token = self.peek()
        if token in (("op", "+"), ("op", "-")):
            self.take()
            return (token[1], left, self.expr())
        return left

    def term(self):
        node = self.unary()
        while self.peek() in (("op", "*"), ("op", "/")):
            op = self.take()[1]
            node = (op, node, self.unary())
        return node

    def unary(self):
        if self.peek() == ("op", "-"):
            self.take()
            return ("neg", self.unary())
        return self.atom()

    def atom(self):
        token = self.take()
        if token[0] == "num":
            return ("num", token[1])
        if token == ("op", "("):
            node = self.expr()
            if self.take() != ("op", ")"):
                raise SyntaxError("expected ')'")
            return node
        raise SyntaxError(f"unexpected token {token[1]!r}")


def parse(tokens):
    return Parser(tokens).parse()
