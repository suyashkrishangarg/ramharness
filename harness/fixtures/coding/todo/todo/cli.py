import argparse
import sys

from .store import TodoStore

DEFAULT_FILE = "todos.json"


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(prog="todo")
    parser.add_argument("--file", default=DEFAULT_FILE)
    sub = parser.add_subparsers(dest="command", required=True)
    add = sub.add_parser("add", help="add a todo")
    add.add_argument("title")
    done = sub.add_parser("done", help="mark a todo done")
    done.add_argument("id", type=int)
    rm = sub.add_parser("rm", help="delete a todo")
    rm.add_argument("id", type=int)
    ls = sub.add_parser("ls", help="list todos")
    ls.add_argument("--all", action="store_true", help="include done todos")
    args = parser.parse_args(argv)

    store = TodoStore(args.file)
    if args.command == "add":
        print(store.add(args.title))
    elif args.command == "done":
        store.done(args.id)
    elif args.command == "rm":
        store.delete(args.id)
    elif args.command == "ls":
        for item in store.list(include_done=args.all):
            mark = "x" if item["done"] else " "
            print(f"[{mark}] {item['id']}: {item['title']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
