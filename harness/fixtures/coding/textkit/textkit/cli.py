import argparse
import sys

from .slug import slugify
from .wrap import wrap


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(prog="textkit")
    sub = parser.add_subparsers(dest="command", required=True)
    slug = sub.add_parser("slug", help="print the slug of TEXT")
    slug.add_argument("text")
    wrap_cmd = sub.add_parser("wrap", help="wrap FILE to WIDTH columns")
    wrap_cmd.add_argument("file")
    wrap_cmd.add_argument("--width", type=int, default=72)
    args = parser.parse_args(argv)
    if args.command == "slug":
        print(slugify(args.text))
    elif args.command == "wrap":
        with open(args.file, encoding="utf-8") as handle:
            for line in wrap(handle.read(), args.width):
                print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main())
